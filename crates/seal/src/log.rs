use std::collections::{BTreeMap, BTreeSet};

use value::{Digest, Domain, Limits, Writer};

use crate::key::{KEY_ID, authored, strong, verify};
use crate::layout::{
    Anchor, Body, Entry, Kind, Link, Member, Name, Op, Public, Seen, Sender, Wrap,
};
use crate::staging::Prior;
use crate::suite::{self, Suite, named};
use crate::{Device, Entropy, Holder, Key, Message, SealError, unwrap, wrap};

/// docs/spec/sync/seal.yaml, Domains, Entries; docs/spec/sync/keys.yaml, Keyring
const SIGNED_ENTRY: &[u8] = b"convex-embedded/seal/signed-entry\0";
const SIGNED_SENDER: &[u8] = b"convex-embedded/seal/signed-sender\0";

/// docs/spec/sync/keys.yaml, Anchored
pub trait History {
    fn agrees(&self, seen: &Seen) -> Option<bool>;
    /// docs/spec/sync/keys.yaml, Anchored
    fn tenure(&self, device: &[u8; 32], length: u32) -> Option<u64>;
    /// docs/spec/sync/keys.yaml, Anchored
    fn severed(&self, after: u32, before: u32) -> bool;
    fn recipient_at(&self, length: u32) -> Option<[u8; 32]>;
}

/// docs/spec/sync/seal.yaml, Verifier
pub trait Held {
    fn account(&self, root: &Digest) -> Option<&dyn History>;
    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Reappended
    fn reappends(&self, _from: &Seen) -> Option<(&Op, &Digest)> {
        None
    }
    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Reappended
    fn skips(&self, _after: u64, _before: u64, _names: &dyn Fn(&Member) -> bool) -> bool {
        false
    }
    /// docs/spec/sync/keys.yaml, Succeeded
    fn prior(&self) -> Option<&dyn Prior> {
        None
    }
}

/// docs/spec/sync/seal.yaml, Verifier
pub trait Logs: Held {
    fn log(&self, root: &Digest) -> Option<&Log>;
    fn holders(&self, device: &[u8; 32]) -> Vec<Digest>;
}

/// docs/spec/sync/seal.yaml, Spans; docs/spec/sync/keys.yaml, Generation
struct Generation {
    id: [u8; KEY_ID],
    recipient: [u8; 32],
    /// docs/spec/sync/seal.yaml, Spans
    at: u64,
    /// docs/spec/sync/seal.yaml, Spans
    link: Option<Link>,
}

/// docs/spec/sync/seal.yaml, Verifier
pub struct Chain {
    root: Digest,
    name: Name,
    tip: Digest,
    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Anchored
    tips: Vec<Digest>,
    length: u64,
    generations: Vec<Generation>,
    before: (usize, u32),
    /// docs/spec/sync/seal.yaml, Verifier
    ids: BTreeMap<[u8; KEY_ID], usize>,
    publics: BTreeMap<[u8; 32], usize>,
    /// docs/spec/sync/seal.yaml, Published
    published: BTreeMap<[u8; 32], Public>,
}

impl Chain {
    pub(crate) const fn new(root: Digest, name: Name) -> Self {
        Self {
            root,
            name,
            tip: [0; 32],
            tips: Vec::new(),
            length: 0,
            generations: Vec::new(),
            before: (0, 0),
            ids: BTreeMap::new(),
            publics: BTreeMap::new(),
            published: BTreeMap::new(),
        }
    }

    pub(crate) const fn named_as(&self) -> &Name {
        &self.name
    }

    /// docs/spec/sync/keys.yaml, Paged
    #[cfg(feature = "component")]
    pub(crate) const fn resume(&mut self, tip: Digest, length: u32, before: (usize, u32)) {
        self.tip = tip;
        self.length = length as u64;
        self.before = before;
    }

    /// docs/spec/sync/keys.yaml, Strict
    #[cfg(feature = "component")]
    pub(crate) fn spend(&mut self, id: Option<[u8; KEY_ID]>, name: Option<[u8; 32]>) {
        self.ids.extend(id.map(|id| (id, usize::MAX)));
        self.publics.extend(name.map(|name| (name, usize::MAX)));
    }

    pub(crate) fn advance(&mut self, tip: Digest) {
        self.tips.push(tip);
        self.length += 1;
        self.tip = tip;
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Split
    pub(crate) fn kept(&self, answer: &[Entry]) -> Result<usize, SealError> {
        let kept = self.tips.len();
        let Some(last) = kept.checked_sub(1) else {
            return Ok(0);
        };
        let tip = answer.get(last).ok_or_else(SealError::split)?.digest()?;
        if tip == self.tip {
            Ok(kept)
        } else {
            Err(SealError::split())
        }
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Split
    pub(crate) fn follows(&self, entry: &Entry) -> Result<Digest, SealError> {
        if entry.body.prev != self.tip {
            return Err(SealError::unadmitted("an entry out of place"));
        }
        bounded(&entry.body.op)?;
        entry.digest()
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

    /// docs/spec/sync/seal.yaml, Verifier
    #[must_use]
    pub fn digests(&self) -> &[Digest] {
        &self.tips
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Rooted, Hosted
    #[must_use]
    pub fn names(&self, name: &Name) -> bool {
        match (&self.name, name) {
            (
                Name::Row { table, row, .. },
                Name::Row {
                    table: asked,
                    row: id,
                    ..
                },
            ) => table == asked && row == id,
            (held, asked) => held == asked,
        }
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Anchored
    #[must_use]
    pub fn keyed(&self, recipient: &[u8; 32]) -> Option<u64> {
        let at = self.publics.get(recipient)?;
        self.generations.get(*at).map(|generation| generation.at)
    }

    /// docs/spec/sync/seal.yaml, Spans; docs/spec/sync/keys.yaml, Recipient
    pub(crate) fn index_of(&self, recipient: &[u8; 32]) -> Option<usize> {
        self.publics.get(recipient).copied()
    }

    /// docs/spec/sync/seal.yaml, Published
    #[must_use]
    pub fn public(&self, name: &[u8; 32]) -> Option<&Public> {
        self.published.get(name)
    }

    /// docs/spec/sync/seal.yaml, Published
    pub(crate) fn publish(&mut self, name: [u8; 32], public: &Public) {
        self.published.insert(name, public.clone());
    }

    /// docs/spec/sync/seal.yaml, Published
    pub(crate) fn push(
        &mut self,
        id: [u8; KEY_ID],
        recipient: [u8; 32],
        public: &Public,
        link: Option<Link>,
    ) {
        if let Some(older) = self.generations.last() {
            self.published.remove(&older.recipient);
        }
        let at = self.generations.len();
        self.ids.insert(id, at);
        self.publics.insert(recipient, at);
        self.published.insert(recipient, public.clone());
        self.generations.push(Generation {
            id,
            recipient,
            at: self.length() + 1,
            link,
        });
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Strict
    pub(crate) fn fresh(
        &self,
        id: &[u8; KEY_ID],
        recipient: &Public,
        prev: Option<&Link>,
    ) -> Result<[u8; 32], SealError> {
        if prev.is_some() == (self.generations() == 0) {
            return Err(SealError::malformed("a key's link"));
        }
        let name = reaches(recipient)?;
        if self.ids.contains_key(id) || self.publics.contains_key(&name) {
            return Err(SealError::unadmitted("a key an earlier generation named"));
        }
        // docs/spec/fields/sealed.yaml, Ascended
        if self.suite() > recipient.suite {
            return Err(SealError::unadmitted(
                "a key of an older suite than the key before it",
            ));
        }
        Ok(name)
    }

    pub(crate) const fn generations(&self) -> usize {
        self.before.0 + self.generations.len()
    }

    pub(crate) fn suite(&self) -> u32 {
        self.generations
            .last()
            .and_then(|newest| self.published.get(&newest.recipient))
            .map_or(self.before.1, |public| public.suite)
    }

    /// docs/spec/sync/seal.yaml, Spans
    pub(crate) fn made_before(&self, entry: u32) -> usize {
        self.generations
            .partition_point(|generation| generation.at <= u64::from(entry))
    }

    /// docs/spec/sync/seal.yaml, Verifier
    #[must_use]
    pub fn newest(&self) -> Option<u32> {
        u32::try_from(self.generations.len().checked_sub(1)?).ok()
    }

    /// docs/spec/sync/seal.yaml, Verifier
    #[must_use]
    pub fn ordinal(&self, id: &[u8; KEY_ID]) -> Option<u32> {
        u32::try_from(*self.ids.get(id)?).ok()
    }

    /// docs/spec/sync/seal.yaml, Verifier
    #[must_use]
    pub fn link(&self, at: u32) -> Option<&Link> {
        self.generations
            .get(usize::try_from(at).ok()?)?
            .link
            .as_ref()
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/fields/sealed.yaml, Envelope
    #[must_use]
    pub fn generation(&self, at: u32) -> Option<(&[u8; KEY_ID], &[u8; 32])> {
        let generation = self.generations.get(usize::try_from(at).ok()?)?;
        Some((&generation.id, &generation.recipient))
    }

    /// docs/spec/sync/seal.yaml, Verifier
    #[must_use]
    pub fn key(&self) -> Option<(&[u8; KEY_ID], &[u8; 32])> {
        self.generations
            .last()
            .map(|generation| (&generation.id, &generation.recipient))
    }

    /// docs/spec/sync/seal.yaml, Wrapped; docs/spec/sync/keys.yaml, Recipient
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
}

/// docs/spec/sync/seal.yaml, Verifier
pub struct Log {
    chain: Chain,
    members: BTreeMap<[u8; 32], Kind>,
    /// docs/spec/sync/seal.yaml, Published
    recipients: BTreeMap<[u8; 32], [u8; 32]>,
    spent: BTreeSet<[u8; 32]>,
    tenure: BTreeMap<[u8; 32], Vec<(u64, u64)>>,
    /// docs/spec/sync/keys.yaml, Anchored
    dismissals: Vec<(u64, [u8; 32])>,
    /// docs/spec/sync/keys.yaml, Anchored
    dismissal: u64,
    /// docs/spec/sync/seal.yaml, Verifier
    keys: Keys,
    pins: BTreeSet<(Digest, [u8; 32])>,
    /// docs/spec/sync/keys.yaml, Trusted
    joined: Vec<Joined>,
    /// docs/spec/sync/seal.yaml, Verifier
    labels: BTreeMap<[u8; 32], Labeled>,
    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Approved
    approvals: BTreeMap<[u8; 32], [u8; 32]>,
    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Approved
    signers: BTreeSet<[u8; 32]>,
}

impl std::ops::Deref for Log {
    type Target = Chain;

    fn deref(&self) -> &Chain {
        &self.chain
    }
}

/// docs/spec/sync/keys.yaml, Keyed
enum Keys {
    Unkeyed,
    Keyed(Option<Coded>),
    Reset,
}

impl Keys {
    const fn keyed(&self) -> bool {
        matches!(self, Self::Keyed(_))
    }
}

/// docs/spec/sync/seal.yaml, Verifier
pub struct Coded {
    pub generation: u32,
    pub key: [u8; 32],
    pub nonce: [u8; 12],
    pub sealed: [u8; 32],
}

/// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Trusted
pub struct Joined {
    pub generation: u32,
    pub signer: [u8; 32],
    pub nonce: [u8; 12],
    pub sealed: [u8; 112],
}

/// docs/spec/sync/seal.yaml, Verifier
pub struct Labeled {
    pub generation: u32,
    pub nonce: [u8; 12],
    pub sealed: Vec<u8>,
}

impl Log {
    /// docs/spec/sync/seal.yaml, Verifier
    pub fn verify(entries: &[Entry]) -> Result<Self, SealError> {
        let first = entries
            .first()
            .ok_or_else(|| SealError::malformed("an empty log"))?;
        let mut log = Self::open(first)?;
        log.extend(entries)?;
        Ok(log)
    }

    /// docs/spec/sync/seal.yaml, Verifier
    pub fn open(first: &Entry) -> Result<Self, SealError> {
        let Op::Root {
            name: name @ Name::Account { .. },
            member,
            public: Some(public),
        } = &first.body.op
        else {
            return Err(SealError::unadmitted(
                "a log whose first entry is not its root",
            ));
        };
        if first.body.prev != [0; 32] {
            return Err(SealError::unadmitted("a root after another entry"));
        }
        bounded(&first.body.op)?;
        first.check()?;
        if member.kind != Kind::Device
            || first.body.anchor.is_some()
            || first.body.signer != member.key
        {
            return Err(SealError::unadmitted("a root its signer may not make"));
        }
        if !strong(&first.body.signer) {
            return Err(SealError::unadmitted("a weak signer"));
        }
        let root = first.digest()?;
        let mut log = Self {
            chain: Chain::new(root, name.clone()),
            members: BTreeMap::from([(member.key, member.kind)]),
            recipients: BTreeMap::new(),
            spent: BTreeSet::new(),
            tenure: BTreeMap::new(),
            dismissals: Vec::new(),
            dismissal: 0,
            keys: Keys::Unkeyed,
            pins: BTreeSet::new(),
            joined: Vec::new(),
            labels: BTreeMap::new(),
            approvals: BTreeMap::new(),
            signers: BTreeSet::from([member.key]),
        };
        log.turn(&first.body.op, Vec::new());
        log.chain.advance(root);
        let name = reaches(public)?;
        log.publish(member.key, name, public);
        Ok(log)
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Split
    pub fn extend(&mut self, answer: &[Entry]) -> Result<(), SealError> {
        let kept = self.chain.kept(answer)?;
        for entry in &answer[kept..] {
            self.append(entry)?;
        }
        Ok(())
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Split
    fn append(&mut self, entry: &Entry) -> Result<(), SealError> {
        let tip = self.chain.follows(entry)?;
        if entry.body.anchor.is_some() || entry.body.from.is_some() {
            return Err(SealError::malformed("an account entry's anchor"));
        }
        entry.check()?;
        let seated = self
            .members
            .iter()
            .filter(|(_, kind)| **kind == Kind::Device)
            .map(|(key, _)| *key)
            .collect();
        self.own(entry)?;
        self.turn(&entry.body.op, seated);
        if self.members.get(&entry.body.signer) == Some(&Kind::Device) {
            self.signers.insert(entry.body.signer);
        }
        self.chain.advance(tip);
        Ok(())
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Keyring, Linked, Labeled, Approved
    #[expect(
        clippy::too_many_lines,
        reason = "one arm per op an account's log holds"
    )]
    fn own(&mut self, entry: &Entry) -> Result<(), SealError> {
        let signer = entry.body.signer;
        let refused = || SealError::unadmitted("an account entry");
        let by = self.members.get(&signer).copied().ok_or_else(refused)?;
        match (&entry.body.op, by) {
            (
                Op::Add {
                    member,
                    seen: None,
                    via,
                    public: Some(public),
                },
                Kind::Device,
            ) if via.is_empty() && member.kind == Kind::Recovery && !self.holds(Kind::Recovery) => {
                let name = reaches(public)?;
                self.add(member)?;
                self.publish(member.key, name, public);
            }
            (
                Op::Linked {
                    key,
                    nonce,
                    sealed,
                    public,
                },
                Kind::Device,
            ) if !self.holds(Kind::Link) && self.keys.keyed() => {
                let name = reaches(public)?;
                self.add(&Member {
                    kind: Kind::Link,
                    key: *key,
                })?;
                self.publish(*key, name, public);
                self.keys = Keys::Keyed(Some(Coded {
                    generation: self.newest().unwrap_or_default(),
                    key: *key,
                    nonce: *nonce,
                    sealed: *sealed,
                }));
            }
            (
                Op::Approved {
                    member,
                    proof,
                    public,
                },
                Kind::Device,
            ) if self.keys.keyed() => {
                let name = reaches(public)?;
                self.add(&Member {
                    kind: Kind::Device,
                    key: *member,
                })?;
                self.publish(*member, name, public);
                self.approvals.insert(*member, *proof);
            }
            (Op::Labeled { nonce, sealed }, Kind::Device)
                if !self.labels.contains_key(&signer) && self.keys.keyed() =>
            {
                self.labels.insert(
                    signer,
                    Labeled {
                        generation: self.newest().unwrap_or_default(),
                        nonce: *nonce,
                        sealed: sealed.clone(),
                    },
                );
            }
            (
                Op::Add {
                    member,
                    seen: None,
                    via,
                    public: Some(public),
                },
                Kind::Link,
            ) if via.is_empty() && member.kind == Kind::Device && !self.spent.contains(&signer) => {
                let name = reaches(public)?;
                self.add(member)?;
                self.publish(member.key, name, public);
                self.spent.insert(signer);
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
            (Op::Reset { keep, public }, Kind::Recovery) => {
                let name = reaches(public)?;
                self.reset(&signer, keep)?;
                self.publish(*keep, name, public);
            }
            (
                Op::Key {
                    id,
                    recipient,
                    prev,
                },
                Kind::Device,
            ) => self.rotate(id, recipient, prev.as_ref())?,
            (Op::Pin { root }, Kind::Device) => {
                self.pins.insert((*root, signer));
            }
            // docs/spec/sync/keys.yaml, Trusted
            (Op::Joined { nonce, sealed }, Kind::Device) if self.keys.keyed() => {
                self.joined.push(Joined {
                    generation: self.newest().unwrap_or_default(),
                    signer,
                    nonce: *nonce,
                    sealed: *sealed,
                });
            }
            _ => return Err(refused()),
        }
        Ok(())
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Anchored
    fn turn(&mut self, op: &Op, seated: Vec<[u8; 32]>) {
        let place = self.length();
        let (opened, closed) = tenures(op, seated);
        for device in closed {
            close(&mut self.tenure, &device, place);
            self.dismissals.push((place, device));
            self.dismissal = place + 1;
            self.pins.retain(|(_, by)| *by != device);
        }
        if let Some(device) = opened {
            self.tenure
                .entry(device)
                .or_default()
                .push((place, u64::MAX));
        }
    }

    /// docs/spec/sync/seal.yaml, Verifier
    fn reset(&mut self, signer: &[u8; 32], keep: &[u8; 32]) -> Result<(), SealError> {
        if !strong(keep) || keep == signer {
            return Err(SealError::unadmitted("a reset's kept device"));
        }
        self.dismissal = self.length() + 1;
        self.members = BTreeMap::from([(*signer, Kind::Recovery), (*keep, Kind::Device)]);
        self.approvals.retain(|device, _| device == keep);
        self.signers.clear();
        self.keys = Keys::Reset;
        Ok(())
    }

    /// docs/spec/sync/seal.yaml, Entries
    fn rotate(
        &mut self,
        id: &[u8; KEY_ID],
        recipient: &Public,
        prev: Option<&Link>,
    ) -> Result<(), SealError> {
        let name = self.chain.fresh(id, recipient, prev)?;
        if self
            .members
            .keys()
            .any(|member| !self.recipients.contains_key(member))
        {
            return Err(SealError::unadmitted("a member with no public"));
        }
        if !self.keys.keyed() {
            self.keys = Keys::Keyed(None);
        }
        self.chain.push(*id, name, recipient, prev.cloned());
        Ok(())
    }

    /// docs/spec/sync/keys.yaml, Anchored
    #[must_use]
    pub fn anchor(&self) -> Option<Anchor> {
        Some(Anchor {
            account: *self.root(),
            length: u32::try_from(self.length()).ok()?,
            tip: *self.tip(),
        })
    }

    /// docs/spec/sync/keys.yaml, Anchored
    #[must_use]
    pub fn seen(&self) -> Option<Seen> {
        Some(Seen {
            length: u32::try_from(self.length()).ok()?,
            tip: *self.tip(),
        })
    }

    /// docs/spec/sync/keys.yaml, Anchored
    #[must_use]
    pub const fn dismissal(&self) -> u64 {
        self.dismissal
    }

    /// docs/spec/sync/seal.yaml, Spans; docs/spec/sync/keys.yaml, Generation, Sender
    pub(crate) fn signs(&self, at: usize, device: &[u8; 32]) -> bool {
        let Some(generation) = self.chain.generations.get(at) else {
            return false;
        };
        let keyed = generation.at.saturating_sub(1);
        let next =
            (self.chain.generations.get(at + 1)).map_or(u64::MAX, |next| next.at.saturating_sub(1));
        self.tenure.get(device).is_some_and(|spans| {
            spans
                .partition_point(|(added, _)| *added < next)
                .checked_sub(1)
                .and_then(|last| spans.get(last))
                .is_some_and(|(_, removed)| *removed > keyed)
        })
    }

    pub(crate) fn superseded(&self, at: usize) -> bool {
        self.chain.generations.get(at + 1).is_some()
    }

    /// docs/spec/sync/seal.yaml, Published
    fn publish(&mut self, member: [u8; 32], name: [u8; 32], public: &Public) {
        self.chain.publish(name, public);
        self.recipients.insert(member, name);
    }

    /// docs/spec/sync/seal.yaml, Published
    #[must_use]
    pub fn recipient_of(&self, member: &[u8; 32]) -> Option<&[u8; 32]> {
        self.recipients.get(member)
    }

    fn add(&mut self, member: &Member) -> Result<(), SealError> {
        if !strong(&member.key) {
            return Err(SealError::unadmitted("a weak member"));
        }
        if self.members.contains_key(&member.key) {
            return Err(SealError::unadmitted("a member added twice"));
        }
        self.members.insert(member.key, member.kind);
        Ok(())
    }

    fn remove(&mut self, member: &Member) -> Result<(), SealError> {
        if self.members.get(&member.key) != Some(&member.kind) {
            return Err(SealError::unadmitted("a removal of no member"));
        }
        self.members.remove(&member.key);
        if member.kind == Kind::Device {
            self.approvals.remove(&member.key);
            self.signers.remove(&member.key);
        }
        if let Keys::Keyed(coded) = &mut self.keys
            && coded.as_ref().is_some_and(|coded| coded.key == member.key)
        {
            *coded = None;
        }
        Ok(())
    }

    fn holds(&self, kind: Kind) -> bool {
        self.members.values().any(|each| *each == kind)
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Linked
    #[must_use]
    pub const fn coded(&self) -> Option<&Coded> {
        match &self.keys {
            Keys::Keyed(coded) => coded.as_ref(),
            Keys::Unkeyed | Keys::Reset => None,
        }
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Linked
    #[must_use]
    pub const fn unkeyed(&self) -> bool {
        matches!(self.keys, Keys::Reset)
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Linked
    #[must_use]
    pub fn spent(&self, key: &[u8; 32]) -> bool {
        self.spent.contains(key)
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Approved
    #[must_use]
    pub fn approval(&self, device: &[u8; 32]) -> Option<&[u8; 32]> {
        self.approvals.get(device)
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Approved
    #[must_use]
    pub fn signed(&self, device: &[u8; 32]) -> bool {
        self.signers.contains(device)
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Labeled
    #[must_use]
    pub fn label(&self, device: &[u8; 32]) -> Option<&Labeled> {
        self.labels.get(device)
    }

    /// docs/spec/sync/seal.yaml, Verifier
    #[must_use]
    pub fn device(&self, key: &[u8; 32]) -> bool {
        self.members.get(key) == Some(&Kind::Device)
    }

    /// docs/spec/sync/seal.yaml, Verifier
    pub fn devices(&self) -> impl Iterator<Item = &[u8; 32]> + '_ {
        self.tenure.keys()
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/peers.yaml, Room
    #[must_use]
    pub fn seated(&self, device: &[u8; 32]) -> Option<u64> {
        self.tenure
            .get(device)?
            .last()
            .filter(|span| span.1 == u64::MAX)
            .map(|span| span.0)
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/peers.yaml, Admitted
    #[must_use]
    pub fn added(&self, device: &[u8; 32]) -> Option<&Digest> {
        let (from, _) = self.tenure.get(device)?.last()?;
        self.digests().get(usize::try_from(*from).ok()?)
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/peers.yaml, Room
    pub fn vacated(&self) -> impl Iterator<Item = u64> + '_ {
        let spans = self.tenure.values().flatten();
        spans
            .filter(|(_, until)| *until != u64::MAX)
            .map(|(from, _)| *from)
    }

    /// docs/spec/sync/seal.yaml, Verifier
    #[must_use]
    pub fn count(&self) -> usize {
        self.members.len()
    }

    /// docs/spec/sync/seal.yaml, Verifier
    pub fn members(&self) -> impl Iterator<Item = Member> + '_ {
        self.members.iter().map(|(key, kind)| Member {
            kind: *kind,
            key: *key,
        })
    }

    #[must_use]
    pub fn pinned(&self, root: &Digest) -> bool {
        (self.pins.range((*root, [0; 32])..=(*root, [u8::MAX; 32])))
            .next()
            .is_some()
    }

    /// docs/spec/sync/keys.yaml, Trusted
    #[must_use]
    pub fn joined(&self) -> &[Joined] {
        &self.joined
    }

    /// docs/spec/sync/keys.yaml, Trusted
    #[must_use]
    pub fn user(&self) -> Option<&str> {
        match self.chain.named_as() {
            Name::Account { user } => Some(user),
            Name::Row { .. } => None,
        }
    }

    /// docs/spec/sync/keys.yaml, Labeled, Trusted
    #[must_use]
    pub const fn sealable(&self) -> bool {
        self.keys.keyed()
    }
}

impl History for Log {
    fn agrees(&self, seen: &Seen) -> Option<bool> {
        let length = u64::from(seen.length);
        if length > self.length() {
            return None;
        }
        let held = usize::try_from(length)
            .ok()
            .and_then(|length| length.checked_sub(1))
            .and_then(|at| self.digests().get(at));
        Some(held == Some(&seen.tip))
    }

    fn tenure(&self, device: &[u8; 32], length: u32) -> Option<u64> {
        let length = u64::from(length);
        self.tenure
            .get(device)?
            .iter()
            .find(|(from, until)| *from < length && length <= *until)
            .map(|(_, until)| *until)
    }

    fn severed(&self, after: u32, before: u32) -> bool {
        let start = self
            .dismissals
            .partition_point(|(place, _)| *place < u64::from(after));
        self.dismissals
            .get(start)
            .is_some_and(|(place, _)| *place < u64::from(before))
    }

    fn recipient_at(&self, length: u32) -> Option<[u8; 32]> {
        let generations = &self.chain.generations;
        let after = generations.partition_point(|generation| generation.at <= u64::from(length));
        generations
            .get(after.checked_sub(1)?)
            .map(|generation| generation.recipient)
    }
}

/// docs/spec/sync/keys.yaml, Anchored
pub(crate) fn tenures(op: &Op, seated: Vec<[u8; 32]>) -> (Option<[u8; 32]>, Vec<[u8; 32]>) {
    match op {
        Op::Root { member, .. } | Op::Add { member, .. } if member.kind == Kind::Device => {
            (Some(member.key), Vec::new())
        }
        Op::Approved { member, .. } => (Some(*member), Vec::new()),
        Op::Remove { member } if member.kind == Kind::Device => (None, vec![member.key]),
        Op::Reset { keep, .. } => (
            (!seated.contains(keep)).then_some(*keep),
            seated.into_iter().filter(|device| device != keep).collect(),
        ),
        _ => (None, Vec::new()),
    }
}

/// docs/spec/sync/keys.yaml, Reappended
#[must_use]
pub fn carries(was: &Op, op: &Op) -> bool {
    match (was, op) {
        (Op::Add { member: was, .. }, Op::Add { member, .. })
        | (Op::Remove { member: was }, Op::Remove { member }) => was == member,
        (Op::Invited { .. }, Op::Add { member, .. }) => member.kind == Kind::Account,
        (Op::Key { .. }, Op::Key { .. }) => true,
        (
            Op::Invite {
                key: was,
                recipient: before,
            },
            Op::Invite { key, recipient },
        ) => was == key && before == recipient,
        _ => false,
    }
}

fn close(tenure: &mut BTreeMap<[u8; 32], Vec<(u64, u64)>>, device: &[u8; 32], place: u64) {
    if let Some(span) = tenure
        .get_mut(device)
        .and_then(|spans| spans.last_mut())
        .filter(|span| span.1 == u64::MAX)
    {
        span.1 = place;
    }
}

/// docs/spec/sync/seal.yaml, Entries; docs/spec/sync/keys.yaml, Rooted
/// docs/spec/sync/seal.yaml, Published; docs/spec/sync/keys.yaml, Strict;
/// docs/spec/fields/sealed.yaml, Suited
pub(crate) fn reaches(recipient: &Public) -> Result<[u8; 32], SealError> {
    match suite::public(recipient) {
        Ok(_) => Ok(named(recipient)),
        Err(SealError::Unsuited(suite)) => Err(SealError::unsuited(suite)),
        Err(_) => Err(SealError::unadmitted(
            "a key whose public half no wrap reaches",
        )),
    }
}

fn bounded(op: &Op) -> Result<(), SealError> {
    let fits = match op {
        Op::Root {
            name: Name::Row { table, row, .. },
            ..
        } => {
            table.len() <= Limits::IDENTIFIER_LENGTH
                && (row.len() <= Limits::LONGEST_ID
                    || value::Minted::decode(row).is_some_and(|minted| minted.table == table))
        }
        _ => true,
    };
    if fits {
        Ok(())
    } else {
        Err(SealError::limit("a keyring's name"))
    }
}

pub(crate) fn sender_message(
    root: &Digest,
    generation: &[u8; KEY_ID],
    sender: &[u8; KEY_ID],
    writer: &[u8; 16],
    wrap: &Wrap,
) -> Result<Message, SealError> {
    let spelled = Message::new(&[], &mut |out| wrap.encode(out))?;
    let wrapped = Domain::SEAL_WRAP.hash(spelled.bytes());
    Message::new(SIGNED_SENDER, &mut |out| {
        out.raw(root);
        out.raw(generation);
        out.raw(sender);
        out.raw(writer);
        out.raw(&wrapped);
    })
}

impl Entry {
    /// docs/spec/sync/seal.yaml, Entries; docs/spec/sync/keys.yaml, Anchored
    pub fn signed(
        device: &Device,
        prev: Digest,
        anchor: Option<Anchor>,
        op: Op,
    ) -> Result<Self, SealError> {
        Self::reappended(device, prev, anchor, op, None)
    }

    /// docs/spec/sync/seal.yaml, Entries; docs/spec/sync/keys.yaml, Reappended
    pub fn reappended(
        device: &Device,
        prev: Digest,
        anchor: Option<Anchor>,
        op: Op,
        from: Option<Seen>,
    ) -> Result<Self, SealError> {
        bounded(&op)?;
        let body = Body {
            suite: Suite::NEWEST.number(),
            prev,
            signer: device.key(),
            anchor,
            op,
            from,
        };
        let signature = device.sign(&Message::new(SIGNED_ENTRY, &mut |out| body.encode(out))?);
        Ok(Self { body, signature })
    }

    /// docs/spec/sync/seal.yaml, Entries
    #[must_use]
    pub fn size(&self) -> usize {
        let mut out = Writer::measure();
        self.encode(&mut out);
        out.size()
    }

    /// docs/spec/sync/seal.yaml, Entries
    pub fn digest(&self) -> Result<Digest, SealError> {
        let spelled = Message::new(&[], &mut |out| self.encode(out))?;
        Ok(Domain::SEAL_ENTRY.hash(spelled.bytes()))
    }

    /// docs/spec/sync/seal.yaml, Entries, Verified; docs/spec/sync/keys.yaml, Strict
    pub fn check(&self) -> Result<(), SealError> {
        match Suite::decode(self.body.suite)? {
            Suite::Hybrid => {}
        }
        verify(
            &self.body.signer,
            &Message::new(SIGNED_ENTRY, &mut |out| self.body.encode(out))?,
            &self.signature,
        )
    }

    /// docs/spec/sync/seal.yaml, Verified; docs/spec/sync/keys.yaml, Split
    #[must_use]
    pub fn authored(&self) -> bool {
        Message::new(SIGNED_ENTRY, &mut |out| self.body.encode(out))
            .is_ok_and(|message| authored(&self.body.signer, &message, &self.signature))
    }
}

impl Sender {
    /// docs/spec/sync/seal.yaml, Entries; docs/spec/sync/keys.yaml, Sender
    pub fn signed(
        device: &Device,
        entropy: &mut Entropy,
        root: &Digest,
        generation: (&[u8; KEY_ID], &Public),
        writer: &[u8; 16],
        sender: &Key,
    ) -> Result<Self, SealError> {
        let (id, recipient) = generation;
        let wrap = wrap(entropy, root, recipient, sender)?;
        let signature = device.sign(&sender_message(root, id, sender.id(), writer, &wrap)?);
        Ok(Self {
            signer: device.key(),
            writer: *writer,
            wrap,
            signature,
        })
    }

    /// docs/spec/sync/seal.yaml, Entries
    #[must_use]
    pub fn size(&self) -> usize {
        let mut out = Writer::measure();
        self.encode(&mut out);
        out.size()
    }
}
