use std::collections::{BTreeMap, BTreeSet};

use value::{Digest, Domain, Hasher, Limits, Writer};

use crate::key::{KEY_ID, strong, verify};
use crate::layout::{Body, Entry, Kind, Link, Member, Name, Op, Sender, Wrap};
use crate::{Device, Entropy, Holder, Key, Message, SealError, agreement, unwrap, wrap};

/// What an entry's and a sender record's signatures are made under, apart from every other use of
/// the device's seed (docs/spec/sync/keys.yaml, Keyring and Sender).
const SIGNED_ENTRY: &[u8] = b"convex-embedded/seal/signed-entry\0";
const SIGNED_SENDER: &[u8] = b"convex-embedded/seal/signed-sender\0";

/// One wrap row's columns beside its bytes: the member it is wrapped to and that member's X25519
/// recipient, which a `Key` entry's `members` commits to.
#[derive(Clone, Debug, PartialEq)]
pub struct Recipient {
    pub member: Member,
    pub recipient: [u8; 32],
}

/// What a verifier holds beside the log it verifies: the account logs it has verified, by root,
/// and the recipients each key was wrapped to, by the key's id, in member order.
pub trait Held {
    fn account(&self, root: &Digest) -> Option<&Log>;
    fn recipients(&self, key: &[u8; KEY_ID]) -> Option<&[Recipient]>;
}

/// A log's generation as its holder verified it: the key's id and public half, the devices that
/// sign under it, each with the account it signs for (docs/spec/sync/keys.yaml, Generation), and
/// the sealers that were members while it was the newest. A later removal leaves both, so a record
/// under it keeps opening (docs/spec/sync/keys.yaml, Sender).
struct Generation {
    id: [u8; KEY_ID],
    recipient: [u8; 32],
    signers: BTreeMap<[u8; 32], Digest>,
    sealers: BTreeSet<[u8; 32]>,
}

impl Generation {
    fn admits(&self, signer: &[u8; 32]) -> bool {
        self.signers.contains_key(signer) || self.sealers.contains(signer)
    }
}

/// A keyring's log as one device verified it: its root and name, its tip, the members at the
/// tip, every generation in order, and what its ops pinned and named.
pub struct Log {
    root: Digest,
    name: Name,
    tip: Digest,
    length: u64,
    members: BTreeMap<[u8; 32], Kind>,
    generations: Vec<Generation>,
    spent: BTreeSet<[u8; 32]>,
    pins: BTreeSet<Digest>,
    named: Option<String>,
    /// An audience's signers before its first `Key`, each admitted under that key's generation.
    pending: Vec<[u8; 32]>,
}

impl Log {
    /// Verifies a whole log from its root.
    ///
    /// # Errors
    /// An entry out of place, unsigned, past a bound, or signed by a device the log's rules refuse.
    pub fn verify(entries: &[Entry], held: &dyn Held) -> Result<Self, SealError> {
        let (first, rest) = entries
            .split_first()
            .ok_or_else(|| SealError::malformed("an empty log"))?;
        let Op::Root { name, member } = &first.body.op else {
            return Err(SealError::unadmitted(
                "a log whose first entry is not its root",
            ));
        };
        if first.body.prev != [0; 32] {
            return Err(SealError::unadmitted("a root after another entry"));
        }
        bounded(&first.body.op)?;
        first.check()?;
        let mut pending = Vec::new();
        match (name, member.kind) {
            (Name::Account { .. }, Kind::Device) if first.body.signer == member.key => {}
            (Name::Audience { .. }, Kind::Account) => pending.push(first.body.signer),
            _ => return Err(SealError::unadmitted("a root its signer may not make")),
        }
        if !strong(&first.body.signer) {
            return Err(SealError::unadmitted("a weak signer"));
        }
        let root = first.digest()?;
        let mut log = Self {
            root,
            name: name.clone(),
            tip: root,
            length: 1,
            members: BTreeMap::from([(member.key, member.kind)]),
            generations: Vec::new(),
            spent: BTreeSet::new(),
            pins: BTreeSet::new(),
            named: None,
            pending,
        };
        for entry in rest {
            log.append(entry, held)?;
        }
        Ok(log)
    }

    /// Extends a kept log by an answer of it whole: an answer that does not hold this log's tip at
    /// its length is a split, raised and never replacing it (docs/spec/sync/keys.yaml, Split).
    ///
    /// # Errors
    /// A split, or an entry past the tip [`Self::verify`] refuses.
    pub fn extend(&mut self, answer: &[Entry], held: &dyn Held) -> Result<(), SealError> {
        let kept = usize::try_from(self.length).map_err(|_| SealError::split())?;
        let tip = answer
            .get(kept.wrapping_sub(1))
            .ok_or_else(SealError::split)?
            .digest()?;
        if tip != self.tip {
            return Err(SealError::split());
        }
        for entry in &answer[kept..] {
            self.append(entry, held)?;
        }
        Ok(())
    }

    fn append(&mut self, entry: &Entry, held: &dyn Held) -> Result<(), SealError> {
        if entry.body.prev != self.tip {
            return Err(SealError::unadmitted("an entry out of place"));
        }
        bounded(&entry.body.op)?;
        entry.check()?;
        match self.name {
            Name::Account { .. } => self.own(entry)?,
            Name::Audience { .. } => self.audience(entry, held)?,
        }
        self.tip = entry.digest()?;
        self.length += 1;
        Ok(())
    }

    /// An account's entry: signed by a current device, its link member's one `Add` of a device,
    /// or its recovery member's `Reset` and own removal (docs/spec/sync/keys.yaml, Keyring).
    fn own(&mut self, entry: &Entry) -> Result<(), SealError> {
        let signer = entry.body.signer;
        let refused = || SealError::unadmitted("an account entry");
        let by = self.members.get(&signer).copied().ok_or_else(refused)?;
        match (&entry.body.op, by) {
            (
                Op::Add {
                    member,
                    recipient: None,
                },
                Kind::Device,
            ) if matches!(member.kind, Kind::Device | Kind::Link | Kind::Recovery) => {
                self.add(member)?;
            }
            (
                Op::Add {
                    member,
                    recipient: None,
                },
                Kind::Link,
            ) if member.kind == Kind::Device && self.spent.insert(signer) => {
                self.add(member)?;
            }
            (Op::Remove { member }, Kind::Device)
                if matches!(member.kind, Kind::Device | Kind::Link) =>
            {
                self.remove(member)?;
            }
            (Op::Remove { member }, Kind::Recovery)
                if member.kind == Kind::Recovery && member.key == signer =>
            {
                self.remove(member)?;
            }
            (Op::Reset { keep }, Kind::Recovery) => {
                if !strong(keep) {
                    return Err(SealError::unadmitted("a weak device"));
                }
                self.members = BTreeMap::from([(signer, Kind::Recovery), (*keep, Kind::Device)]);
                if let Some(generation) = self.generations.last_mut() {
                    generation.signers.insert(*keep, self.root);
                }
            }
            (
                Op::Key {
                    id,
                    recipient,
                    members,
                    prev,
                },
                Kind::Device,
            ) => {
                self.linked(prev.as_ref())?;
                let mut commitment = Hasher::new(Domain::SEAL_MEMBERS);
                let mut signers = BTreeMap::new();
                for (key, kind) in &self.members {
                    if *kind == Kind::Device {
                        signers.insert(*key, self.root);
                    }
                    commit(
                        &mut commitment,
                        &Recipient {
                            member: Member {
                                kind: *kind,
                                key: *key,
                            },
                            recipient: agreement(key)?,
                        },
                    );
                }
                if commitment.finish() != *members {
                    return Err(SealError::forged("a key's members"));
                }
                self.generations.push(Generation {
                    id: *id,
                    recipient: *recipient,
                    signers,
                    sealers: BTreeSet::new(),
                });
            }
            (Op::Pin { root }, Kind::Device) => {
                self.pins.insert(*root);
            }
            _ => return Err(refused()),
        }
        Ok(())
    }

    /// An audience's entry: signed by a device its newest generation admits for an account still a
    /// member (docs/spec/sync/keys.yaml, Generation); entries before its first `Key` are admitted
    /// under that key's generation.
    fn audience(&mut self, entry: &Entry, held: &dyn Held) -> Result<(), SealError> {
        let signer = entry.body.signer;
        if !self.generations.is_empty() {
            self.admitted(&signer)?;
        }
        match &entry.body.op {
            Op::Add { member, recipient }
                if matches!(member.kind, Kind::Account | Kind::Sealer) =>
            {
                let joining = member.kind == Kind::Account && !self.generations.is_empty();
                if joining != recipient.is_some() {
                    return Err(SealError::malformed("an add's recipient"));
                }
                self.add(member)?;
                if let Some(generation) = self.generations.last_mut() {
                    if let Some(recipient) = recipient {
                        devices(held, &member.key, recipient, &mut generation.signers);
                    }
                    if member.kind == Kind::Sealer {
                        generation.sealers.insert(member.key);
                    }
                }
            }
            Op::Remove { member } if matches!(member.kind, Kind::Account | Kind::Sealer) => {
                self.remove(member)?;
            }
            Op::Key {
                id,
                recipient,
                members,
                prev,
            } => {
                self.linked(prev.as_ref())?;
                let first = self.generations.is_empty();
                let recipients = held
                    .recipients(id)
                    .ok_or_else(|| SealError::unadmitted("a key whose recipients are not held"))?;
                let mut commitment = Hasher::new(Domain::SEAL_MEMBERS);
                let mut signers = BTreeMap::new();
                let mut counted = 0;
                let mut last: Option<&Recipient> = None;
                for each in recipients {
                    if last.is_some_and(|last| order(last) >= order(each)) {
                        return Err(SealError::malformed("recipients out of order"));
                    }
                    last = Some(each);
                    if self.members.get(&each.member.key) != Some(&Kind::Account)
                        || each.member.kind != Kind::Account
                    {
                        continue;
                    }
                    counted += 1;
                    commit(&mut commitment, each);
                    devices(held, &each.member.key, &each.recipient, &mut signers);
                }
                let accounts = self
                    .members
                    .values()
                    .filter(|kind| **kind == Kind::Account)
                    .count();
                if counted != accounts || commitment.finish() != *members {
                    return Err(SealError::forged("a key's members"));
                }
                let sealers = self
                    .members
                    .iter()
                    .filter(|(_, kind)| **kind == Kind::Sealer)
                    .map(|(key, _)| *key)
                    .collect();
                self.generations.push(Generation {
                    id: *id,
                    recipient: *recipient,
                    signers,
                    sealers,
                });
                if first {
                    for signer in std::mem::take(&mut self.pending).iter().chain([&signer]) {
                        self.admitted(signer)?;
                    }
                }
            }
            Op::Named { row } if self.named.is_none() => self.named = Some(row.clone()),
            _ => return Err(SealError::unadmitted("an audience entry")),
        }
        if self.generations.is_empty() {
            self.pending.push(signer);
        }
        Ok(())
    }

    fn admitted(&self, signer: &[u8; 32]) -> Result<(), SealError> {
        let account = self
            .generations
            .last()
            .and_then(|generation| generation.signers.get(signer));
        match account {
            Some(account) if self.members.get(account) == Some(&Kind::Account) => Ok(()),
            _ => Err(SealError::unadmitted("an audience entry's signer")),
        }
    }

    fn add(&mut self, member: &Member) -> Result<(), SealError> {
        if member.kind != Kind::Account && !strong(&member.key) {
            return Err(SealError::unadmitted("a weak member"));
        }
        if self.members.insert(member.key, member.kind).is_some() {
            return Err(SealError::unadmitted("a member added twice"));
        }
        if member.kind == Kind::Device
            && let Some(generation) = self.generations.last_mut()
        {
            generation.signers.insert(member.key, self.root);
        }
        Ok(())
    }

    fn remove(&mut self, member: &Member) -> Result<(), SealError> {
        match self.members.remove(&member.key) {
            Some(kind) if kind == member.kind => Ok(()),
            _ => Err(SealError::unadmitted("a removal of no member")),
        }
    }

    fn linked(&self, prev: Option<&Link>) -> Result<(), SealError> {
        if prev.is_some() == self.generations.is_empty() {
            return Err(SealError::malformed("a key's link"));
        }
        Ok(())
    }

    /// Whether this log names `name`, by its root or, for an audience adopted after an offline
    /// create, by its one `Named` id (docs/spec/sync/keys.yaml, Rooted).
    #[must_use]
    pub fn names(&self, name: &Name) -> bool {
        if &self.name == name {
            return true;
        }
        match (&self.name, name, &self.named) {
            (Name::Audience { table, .. }, Name::Audience { table: other, row }, Some(named)) => {
                table == other && row == named
            }
            _ => false,
        }
    }

    /// Refuses sealing to this keyring for a row of `name` unless it names that row and admits
    /// `account` (docs/spec/sync/keys.yaml, Rooted).
    ///
    /// # Errors
    /// A keyring named for another row, or one that does not admit the account.
    pub fn rooted(&self, name: &Name, account: &Digest) -> Result<(), SealError> {
        if !self.names(name) {
            return Err(SealError::unadmitted("a keyring named for another row"));
        }
        if self.members.get(account) != Some(&Kind::Account) {
            return Err(SealError::unadmitted(
                "a keyring that does not admit the account",
            ));
        }
        Ok(())
    }

    #[must_use]
    pub const fn root(&self) -> &Digest {
        &self.root
    }

    #[must_use]
    pub const fn tip(&self) -> &Digest {
        &self.tip
    }

    #[must_use]
    pub const fn length(&self) -> u64 {
        self.length
    }

    /// The newest generation's id and public half, which a new member is wrapped to.
    #[must_use]
    pub fn key(&self) -> Option<(&[u8; KEY_ID], &[u8; 32])> {
        self.generations
            .last()
            .map(|generation| (&generation.id, &generation.recipient))
    }

    #[must_use]
    pub fn pinned(&self, root: &Digest) -> bool {
        self.pins.contains(root)
    }

    /// Opens the newest generation's wrap to `holder`, checking its id and that its public half is
    /// the one the log names (docs/spec/sync/keys.yaml, Recipient).
    ///
    /// # Errors
    /// A log with no key, or a wrap that does not open to it.
    pub fn unwrap(&self, holder: &Holder, wrapped: &Wrap) -> Result<(Key, Holder), SealError> {
        let generation = self
            .generations
            .last()
            .ok_or_else(|| SealError::unadmitted("a keyring with no key"))?;
        let key = unwrap(holder, &self.root, &generation.id, wrapped)?;
        let opened = key.holder()?;
        if opened.public() == &generation.recipient {
            Ok((key, opened))
        } else {
            Err(SealError::forged("a generation's public half"))
        }
    }

    /// The sender key a sender record wraps to `generation`, admitted only when its signer belonged
    /// under that generation: a device it admits or a sealer that was a member while it was the
    /// newest (docs/spec/sync/keys.yaml, Sender).
    ///
    /// # Errors
    /// A record whose signature fails, whose signer is not admitted, or whose wrap does not open.
    pub fn sender(
        &self,
        generation: (&Key, &Holder),
        id: &[u8; KEY_ID],
        record: &Sender,
    ) -> Result<Key, SealError> {
        let (key, holder) = generation;
        let admits = self
            .generations
            .iter()
            .find(|each| &each.id == key.id())
            .ok_or_else(|| SealError::unadmitted("a sender record of no generation"))?;
        verify(
            &record.signer,
            &sender_message(&self.root, key.id(), id, &record.wrap)?,
            &record.signature,
        )?;
        if !admits.admits(&record.signer) {
            return Err(SealError::forged("a sender record's signer"));
        }
        unwrap(holder, &self.root, id, &record.wrap)
    }
}

/// The devices `account`'s log admits at its generation whose public half is `recipient`, filed
/// as signing for `account`.
fn devices(
    held: &dyn Held,
    account: &Digest,
    recipient: &[u8; 32],
    signers: &mut BTreeMap<[u8; 32], Digest>,
) {
    let Some(log) = held.account(account) else {
        return;
    };
    if &log.root != account {
        return;
    }
    if let Some(generation) = log
        .generations
        .iter()
        .find(|generation| &generation.recipient == recipient)
    {
        for device in generation.signers.keys() {
            signers.insert(*device, *account);
        }
    }
}

const fn order(recipient: &Recipient) -> ([u8; 32], u8) {
    (recipient.member.key, recipient.member.kind as u8)
}

fn commit(hash: &mut Hasher, recipient: &Recipient) {
    hash.fixed(&[recipient.member.kind as u8])
        .fixed(&recipient.member.key)
        .fixed(&recipient.recipient);
}

/// The commitment a `Key` entry's `members` holds: its recipients, in member order.
///
/// # Errors
/// Recipients not in strictly ascending member order.
pub fn committed(recipients: &[Recipient]) -> Result<Digest, SealError> {
    let mut hash = Hasher::new(Domain::SEAL_MEMBERS);
    for pair in recipients.windows(2) {
        if order(&pair[0]) >= order(&pair[1]) {
            return Err(SealError::malformed("recipients out of order"));
        }
    }
    for recipient in recipients {
        commit(&mut hash, recipient);
    }
    Ok(hash.finish())
}

/// Refuses an op whose names are past Convex's bounds, `limitExceeded`: a table past its longest
/// identifier, an id past its longest id.
fn bounded(op: &Op) -> Result<(), SealError> {
    let fits = match op {
        Op::Root {
            name: Name::Account { user },
            ..
        } => user.len() <= Limits::LONGEST_ID,
        Op::Root {
            name: Name::Audience { table, row },
            ..
        } => table.len() <= Limits::IDENTIFIER_LENGTH && row.len() <= Limits::LONGEST_ID,
        Op::Named { row } => row.len() <= Limits::LONGEST_ID,
        _ => true,
    };
    if fits {
        Ok(())
    } else {
        Err(SealError::limit("a keyring's name"))
    }
}

fn sender_message(
    root: &Digest,
    generation: &[u8; KEY_ID],
    sender: &[u8; KEY_ID],
    wrap: &Wrap,
) -> Result<Message, SealError> {
    let mut hash = Hasher::new(Domain::SEAL_WRAP);
    hash.fixed(&wrap.enc).fixed(&wrap.sealed);
    let wrapped = hash.finish();
    Message::new(SIGNED_SENDER, &mut |out| {
        out.raw(root);
        out.raw(generation);
        out.raw(sender);
        out.raw(&wrapped);
    })
}

impl Entry {
    /// An entry `device` signs at `prev`, its op's names bounded.
    ///
    /// # Errors
    /// A name past Convex's bounds, `limitExceeded`.
    pub fn signed(device: &Device, prev: Digest, op: Op) -> Result<Self, SealError> {
        bounded(&op)?;
        let body = Body {
            prev,
            signer: device.key(),
            op,
        };
        let signature = device.sign(&Message::new(SIGNED_ENTRY, &mut |out| body.encode(out))?);
        Ok(Self { body, signature })
    }

    /// The bytes it takes in a row, from its layout.
    #[must_use]
    pub fn size(&self) -> usize {
        let mut out = Writer::measure();
        self.encode(&mut out);
        out.size()
    }

    /// The digest the next entry's `prev` names.
    ///
    /// # Errors
    /// None for an entry within its bounds.
    pub fn digest(&self) -> Result<Digest, SealError> {
        let spelled = Message::new(&[], &mut |out| self.encode(out))?;
        Ok(Domain::SEAL_ENTRY.hash(spelled.bytes()))
    }

    fn check(&self) -> Result<(), SealError> {
        verify(
            &self.body.signer,
            &Message::new(SIGNED_ENTRY, &mut |out| self.body.encode(out))?,
            &self.signature,
        )
    }
}

impl Sender {
    /// The sender record `device` signs for the sender key it drew for `generation` of the keyring
    /// `root`: the key wrapped to the generation's public half (docs/spec/sync/keys.yaml, Sender).
    ///
    /// # Errors
    /// A generation public half that is not a key.
    pub fn signed(
        device: &Device,
        entropy: &mut Entropy,
        root: &Digest,
        generation: (&[u8; KEY_ID], &[u8; 32]),
        sender: &Key,
    ) -> Result<Self, SealError> {
        let (id, recipient) = generation;
        let wrap = wrap(entropy, root, recipient, sender)?;
        let signature = device.sign(&sender_message(root, id, sender.id(), &wrap)?);
        Ok(Self {
            signer: device.key(),
            wrap,
            signature,
        })
    }

    /// The bytes it takes in a row, from its layout.
    #[must_use]
    pub fn size(&self) -> usize {
        let mut out = Writer::measure();
        self.encode(&mut out);
        out.size()
    }
}
