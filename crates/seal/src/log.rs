use std::collections::{BTreeMap, BTreeSet};

use value::{Digest, Domain, Hasher, Limits, Writer};

use crate::key::{KEY_ID, authored, strong, verify};
use crate::layout::{Anchor, Body, Entry, Kind, Link, Member, Name, Op, Sender, Wrap};
use crate::wrap::wrappable;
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
/// by each entry's digest and by each device they ever held, the recipients each audience key
/// filed past the generation before it, by the key's id, in member order, once read whole, and
/// whether each account log is read to the length the deployment last answered.
pub trait Held {
    fn account(&self, root: &Digest) -> Option<&Log>;
    /// A `Key`'s recipients that differ from the generation before it, once read whole: none
    /// while unread or only partly read, which the `Key` waits on (docs/spec/sync/keys.yaml,
    /// Staged).
    fn recipients(&self, key: &[u8; KEY_ID]) -> Option<&[Recipient]>;
    /// The account logs that ever held `device`, found without a walk of every member.
    fn holders(&self, device: &[u8; 32]) -> Vec<Digest>;
    /// The account log holding the entry whose digest is `tip`.
    fn anchored(&self, tip: &Digest) -> Option<&Log>;
    /// Whether `root`'s log is held as far as the deployment last answered it, so an entry it
    /// lacks is not coming (docs/spec/sync/keys.yaml, Anchored).
    fn read(&self, root: &Digest) -> bool;
}

/// A log's generation as its holder verified it: the key's id and public half, and the devices
/// that sign under it, each with the account it signs for (docs/spec/sync/keys.yaml, Generation).
/// A later removal leaves them, so a record under it keeps opening (docs/spec/sync/keys.yaml,
/// Sender).
struct Generation {
    id: [u8; KEY_ID],
    recipient: [u8; 32],
    /// An account's: the length of its log once its `Key` joined it.
    at: u64,
    /// The previous generation's secret sealed under this one, past the first.
    link: Option<Link>,
    /// An account's: the devices it admits. An audience's: the devices found so far of the
    /// accounts in `accounts`, an index of what their own logs answer.
    signers: BTreeMap<[u8; 32], Digest>,
    /// An audience's: each account it is wrapped to, and the public half of the account generation
    /// it is wrapped at.
    accounts: BTreeMap<Digest, [u8; 32]>,
}

impl Generation {
    fn new(id: [u8; KEY_ID], recipient: [u8; 32], at: u64, link: Option<Link>) -> Self {
        Self {
            id,
            recipient,
            at,
            link,
            signers: BTreeMap::new(),
            accounts: BTreeMap::new(),
        }
    }

    /// The account `signer` signs for: read from each account's own log as held now, so a device
    /// the account adds or keeps at the generation this one wraps after this `Key` is found by a
    /// log kept since as by one verified afresh.
    fn account(&self, held: &dyn Held, signer: &[u8; 32]) -> Option<Digest> {
        if let Some(account) = self.signers.get(signer) {
            return Some(*account);
        }
        held.holders(signer).into_iter().find(|account| {
            self.accounts.get(account).is_some_and(|recipient| {
                wrapped_at(held, account, recipient)
                    .is_some_and(|generation| generation.signers.contains_key(signer))
            })
        })
    }

    fn admits(&self, held: &dyn Held, signer: &[u8; 32]) -> bool {
        self.account(held, signer).is_some()
    }

    /// The member account an audience entry's signer signs for: the account whose log holds its
    /// anchor's tip, never one a device key copied into another account resolves to, while that
    /// account is a member and the signer a device of the generation it is wrapped at. While no
    /// held log holds the tip and an account it is wrapped to is held shorter than the anchor and
    /// not yet read as far as the deployment answered, that account's log is waited for
    /// (docs/spec/sync/keys.yaml, Anchored).
    fn admitted(
        &self,
        held: &dyn Held,
        members: &BTreeMap<[u8; 32], Kind>,
        signer: &[u8; 32],
        anchor: &Anchor,
    ) -> Result<Digest, SealError> {
        let Some(account) = held.anchored(&anchor.tip).map(|log| log.root) else {
            let behind = self.accounts.keys().find(|account| {
                !held.read(account)
                    && held
                        .account(account)
                        .is_some_and(|log| log.length < u64::from(anchor.length))
            });
            return Err(behind.map_or_else(
                || SealError::unadmitted("an anchor no member's log holds"),
                |account| SealError::behind(*account),
            ));
        };
        let recipient = self
            .accounts
            .get(&account)
            .ok_or_else(|| SealError::unadmitted("an audience entry's signer"))?;
        let generation = wrapped(held, &account, recipient)?;
        if members.get(&account) != Some(&Kind::Account)
            || !(generation.signers.contains_key(signer)
                || self.signers.get(signer) == Some(&account))
        {
            return Err(SealError::unadmitted("an audience entry's signer"));
        }
        Ok(account)
    }

    /// Wraps `account` at its generation `at`, whose public half is `recipient`.
    fn wrap(&mut self, account: &Digest, recipient: &[u8; 32], at: &Self) {
        self.accounts.insert(*account, *recipient);
        for device in at.signers.keys() {
            self.signers.insert(*device, *account);
        }
    }
}

/// The generation of `account`'s held log whose public half is `recipient`, waited for while that
/// log is not yet read as far as the deployment answered, and refused once it is
/// (docs/spec/sync/keys.yaml, Recipient, Anchored).
fn wrapped<'h>(
    held: &'h dyn Held,
    account: &Digest,
    recipient: &[u8; 32],
) -> Result<&'h Generation, SealError> {
    match wrapped_at(held, account, recipient) {
        Some(generation) => Ok(generation),
        None if held.read(account) => Err(SealError::unadmitted(
            "a recipient no generation of its account's log names",
        )),
        None => Err(SealError::behind(*account)),
    }
}

/// The generation of `account`'s held log whose public half is `recipient`.
fn wrapped_at<'h>(
    held: &'h dyn Held,
    account: &Digest,
    recipient: &[u8; 32],
) -> Option<&'h Generation> {
    let log = held.account(account).filter(|log| &log.root == account)?;
    log.publics
        .get(recipient)
        .and_then(|at| log.generations.get(*at))
}

/// A keyring's log as one device verified it: its root and name, its tip, the members at the
/// tip, every generation in order, what its ops pinned, and whom each account was admitted by.
pub struct Log {
    root: Digest,
    name: Name,
    tip: Digest,
    length: u64,
    members: BTreeMap<[u8; 32], Kind>,
    generations: Vec<Generation>,
    /// Each generation's place, by its id and by its public half: no two share either.
    ids: BTreeMap<[u8; KEY_ID], usize>,
    publics: BTreeMap<[u8; 32], usize>,
    spent: BTreeSet<[u8; 32]>,
    /// An account's: each entry's digest by its place, and each device's spans of membership, the
    /// place of the entry adding it and of the one removing it (docs/spec/sync/keys.yaml, Anchored).
    tips: Vec<Digest>,
    tenure: BTreeMap<[u8; 32], Vec<(u64, u64)>>,
    /// A `Reset` no `Key` has followed yet: no `Linked` or `Labeled` until one does
    /// (docs/spec/sync/keys.yaml, Linked, Labeled).
    unkeyed: bool,
    pins: BTreeSet<Digest>,
    /// An audience's signers before its first `Key`, each with its entry's anchor, admitted under
    /// that key's generation.
    pending: Vec<([u8; 32], Anchor)>,
    /// An audience's: the length of each member account's log its entries' anchors have reached
    /// (docs/spec/sync/keys.yaml, Anchored).
    reached: BTreeMap<Digest, u64>,
    /// An audience's members joined before its first `Key`: each with its joining entry's signer
    /// and place, admitted once that key names the signer's account.
    joining: Vec<(Digest, [u8; 32], u64)>,
    /// Each account an audience admitted, last: the member account whose device signed its root or
    /// `Add`, and that entry's place (docs/spec/sync/keys.yaml, Trusted).
    admissions: BTreeMap<Digest, (Digest, u64)>,
    /// Each member an audience admitted past its first `Key`, last: the device whose `Add` admitted
    /// it, which a re-key carries only while its account holds it (docs/spec/sync/keys.yaml,
    /// Anchored).
    adders: BTreeMap<[u8; 32], [u8; 32]>,
    /// Each member an audience removed past its first `Key` and not added since, last: the device
    /// whose `Remove` removed it and the account it signed for, which a re-key undoes once that
    /// account no longer holds the device (docs/spec/sync/keys.yaml, Anchored).
    removers: BTreeMap<[u8; 32], ([u8; 32], Digest)>,
    /// Each member an audience removed, last: the `Remove`'s place.
    removals: BTreeMap<Digest, u64>,
    /// The members an audience removed past its newest `Key` and not added since, whom no
    /// generation is re-keyed past yet (docs/spec/sync/keys.yaml, Generation).
    removing: BTreeSet<Digest>,
    /// The log an audience succeeds, at the length and tip its creator verified it to
    /// (docs/spec/sync/keys.yaml, Succeeded).
    succeeds: Option<(Digest, u32, Digest)>,
    /// An account's current link, and each device's label of itself.
    coded: Option<Coded>,
    labels: BTreeMap<[u8; 32], Labeled>,
}

/// An account's `Linked` entry, at the generation newest at its place.
pub struct Coded {
    pub generation: u32,
    pub key: [u8; 32],
    pub nonce: [u8; 12],
    pub sealed: [u8; 32],
}

/// A device's `Labeled` entry, at the generation newest at its place.
pub struct Labeled {
    pub generation: u32,
    pub nonce: [u8; 12],
    pub sealed: Vec<u8>,
}

impl Log {
    /// Verifies a whole log from its root.
    ///
    /// # Errors
    /// An entry out of place, unsigned, past a bound, or signed by a device the log's rules refuse.
    pub fn verify(entries: &[Entry], held: &dyn Held) -> Result<Self, SealError> {
        let first = entries
            .first()
            .ok_or_else(|| SealError::malformed("an empty log"))?;
        let mut log = Self::open(first)?;
        log.extend(entries, held)?;
        Ok(log)
    }

    /// A log of its root alone, the entries past it each verified by [`Self::extend`].
    ///
    /// # Errors
    /// A first entry that is no root, unsigned, past a bound, or one its signer may not make.
    pub fn open(first: &Entry) -> Result<Self, SealError> {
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
        let mut joining = Vec::new();
        let mut tenure = BTreeMap::new();
        match (name, member.kind, &first.body.anchor) {
            (Name::Account { .. }, Kind::Device, None) if first.body.signer == member.key => {
                tenure.insert(member.key, vec![(0, u64::MAX)]);
            }
            (Name::Audience { .. }, Kind::Account, Some(anchor)) => {
                pending.push((first.body.signer, anchor.clone()));
                joining.push((member.key, first.body.signer, 0));
            }
            _ => return Err(SealError::unadmitted("a root its signer may not make")),
        }
        if !strong(&first.body.signer) {
            return Err(SealError::unadmitted("a weak signer"));
        }
        let root = first.digest()?;
        let tips = if tenure.is_empty() {
            Vec::new()
        } else {
            vec![root]
        };
        Ok(Self {
            root,
            name: name.clone(),
            tip: root,
            length: 1,
            members: BTreeMap::from([(member.key, member.kind)]),
            generations: Vec::new(),
            ids: BTreeMap::new(),
            publics: BTreeMap::new(),
            spent: BTreeSet::new(),
            tips,
            tenure,
            unkeyed: false,
            pins: BTreeSet::new(),
            pending,
            reached: BTreeMap::new(),
            joining,
            admissions: BTreeMap::new(),
            adders: BTreeMap::new(),
            removers: BTreeMap::new(),
            removals: BTreeMap::new(),
            removing: BTreeSet::new(),
            succeeds: None,
            coded: None,
            labels: BTreeMap::new(),
        })
    }

    /// Extends a kept log by an answer of it whole: an answer that does not hold this log's tip at
    /// its length is a split, raised and never replacing it (docs/spec/sync/keys.yaml, Split). The
    /// entries before one it refuses or waits on are kept.
    ///
    /// # Errors
    /// A split, an entry past the tip [`Self::verify`] refuses, or one whose anchor waits on an
    /// account log (`Behind`).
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

    /// Every check an entry's op makes runs before it changes the log, so an entry refused leaves
    /// it as it was (docs/spec/sync/keys.yaml, Split).
    fn append(&mut self, entry: &Entry, held: &dyn Held) -> Result<(), SealError> {
        if entry.body.prev != self.tip {
            return Err(SealError::unadmitted("an entry out of place"));
        }
        bounded(&entry.body.op)?;
        entry.check()?;
        let tip = entry.digest()?;
        match self.name {
            Name::Account { .. } => {
                if entry.body.anchor.is_some() {
                    return Err(SealError::malformed("an account entry's anchor"));
                }
                self.own(entry)?;
                self.tips.push(tip);
            }
            Name::Audience { .. } => self.audience(entry, held)?,
        }
        self.tip = tip;
        self.length += 1;
        Ok(())
    }

    /// An account's entry: signed by a current device, its link member's one `Add` of a device,
    /// or its recovery member's `Reset` and own removal; a link member is added only by a device's
    /// `Linked` and a recovery member by its `Add`, each only while the log holds none, and each
    /// device labels itself once (docs/spec/sync/keys.yaml, Keyring, Linked, Labeled).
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
            ) if member.kind == Kind::Device
                || (member.kind == Kind::Recovery && !self.holds(Kind::Recovery)) =>
            {
                self.add(member)?;
            }
            (Op::Linked { key, nonce, sealed }, Kind::Device)
                if !self.holds(Kind::Link) && !self.generations.is_empty() && !self.unkeyed =>
            {
                self.add(&Member {
                    kind: Kind::Link,
                    key: *key,
                })?;
                self.coded = Some(Coded {
                    generation: self.newest().unwrap_or_default(),
                    key: *key,
                    nonce: *nonce,
                    sealed: *sealed,
                });
            }
            (Op::Labeled { nonce, sealed }, Kind::Device)
                if !self.labels.contains_key(&signer)
                    && !self.generations.is_empty()
                    && !self.unkeyed =>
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
                    recipient: None,
                },
                Kind::Link,
            ) if member.kind == Kind::Device && !self.spent.contains(&signer) => {
                self.add(member)?;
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
            (Op::Reset { keep }, Kind::Recovery) => self.reset(&signer, keep)?,
            (
                Op::Key {
                    id,
                    recipient,
                    members,
                    prev,
                },
                Kind::Device,
            ) => self.rotate(id, recipient, members, prev.as_ref())?,
            (Op::Pin { root }, Kind::Device) => {
                self.pins.insert(*root);
            }
            _ => return Err(refused()),
        }
        Ok(())
    }

    /// An account's `Reset` by its recovery member `signer`: every member but it and the device
    /// it keeps leaves, no `Linked` or `Labeled` until the next `Key`.
    fn reset(&mut self, signer: &[u8; 32], keep: &[u8; 32]) -> Result<(), SealError> {
        if !strong(keep) || keep == signer {
            return Err(SealError::unadmitted("a reset's kept device"));
        }
        let place = self.length;
        for (key, kind) in &self.members {
            if *kind == Kind::Device && key != keep {
                close(&mut self.tenure, key, place);
            }
        }
        if self.members.get(keep) != Some(&Kind::Device) {
            self.tenure
                .entry(*keep)
                .or_default()
                .push((place, u64::MAX));
        }
        self.members = BTreeMap::from([(*signer, Kind::Recovery), (*keep, Kind::Device)]);
        self.coded = None;
        self.unkeyed = true;
        if let Some(generation) = self.generations.last_mut() {
            generation.signers.insert(*keep, self.root);
        }
        Ok(())
    }

    /// An account's `Key`: a fresh generation committing to every member its place holds.
    fn rotate(
        &mut self,
        id: &[u8; KEY_ID],
        recipient: &[u8; 32],
        members: &Digest,
        prev: Option<&Link>,
    ) -> Result<(), SealError> {
        self.linked(prev)?;
        self.fresh(id, recipient)?;
        let mut commitment = Hasher::new(Domain::SEAL_MEMBERS);
        let mut generation = Generation::new(*id, *recipient, self.length + 1, prev.cloned());
        for (key, kind) in &self.members {
            if *kind == Kind::Device {
                generation.signers.insert(*key, self.root);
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
        self.unkeyed = false;
        self.push(generation);
        Ok(())
    }

    /// The member account an audience entry's signer signs for at the newest generation, its
    /// anchor admitted there; none before the first (docs/spec/sync/keys.yaml, Generation).
    fn signer(
        &self,
        held: &dyn Held,
        signer: &[u8; 32],
        anchor: &Anchor,
    ) -> Result<Option<Digest>, SealError> {
        let Some(generation) = self.generations.last() else {
            return Ok(None);
        };
        let account = generation.admitted(held, &self.members, signer, anchor)?;
        let reached = self.reached.get(&account).copied();
        anchored(held, generation, reached, &account, signer, anchor)?;
        Ok(Some(account))
    }

    /// docs/spec/sync/keys.yaml, Anchored: whether `device` was a device of this account at the
    /// prefix `anchor` names, which must be one this log holds.
    fn anchors(&self, anchor: &Anchor, device: &[u8; 32]) -> Result<(), SealError> {
        let length = u64::from(anchor.length);
        if length > self.length {
            return Err(SealError::behind(self.root));
        }
        let tip = usize::try_from(length)
            .ok()
            .and_then(|length| length.checked_sub(1))
            .and_then(|at| self.tips.get(at));
        if tip != Some(&anchor.tip) {
            return Err(SealError::forged("an entry's anchor"));
        }
        let member = self.tenure.get(device).is_some_and(|spans| {
            spans
                .iter()
                .any(|(from, until)| *from < length && length <= *until)
        });
        if member {
            Ok(())
        } else {
            Err(SealError::unadmitted(
                "an entry signed after its signer's removal",
            ))
        }
    }

    /// An account's entries' digests, in log order: what each audience entry's anchor names.
    #[must_use]
    pub fn digests(&self) -> &[Digest] {
        &self.tips
    }

    /// The length of an account's log once the `Key` of its generation whose public half is
    /// `recipient` joined it (docs/spec/sync/keys.yaml, Anchored).
    #[must_use]
    pub fn keyed(&self, recipient: &[u8; 32]) -> Option<u64> {
        let at = self.publics.get(recipient)?;
        self.generations.get(*at).map(|generation| generation.at)
    }

    /// The length of `account`'s log an audience's entries' anchors have reached.
    #[must_use]
    pub fn reached(&self, account: &Digest) -> Option<u64> {
        self.reached.get(account).copied()
    }

    /// This account's log as a device holds it, which each audience entry it signs is anchored to
    /// (docs/spec/sync/keys.yaml, Anchored).
    #[must_use]
    pub fn anchor(&self) -> Option<Anchor> {
        Some(Anchor {
            length: u32::try_from(self.length).ok()?,
            tip: self.tip,
        })
    }

    fn reach(&mut self, account: Digest, anchor: &Anchor) {
        let reached = self.reached.entry(account).or_default();
        *reached = (*reached).max(u64::from(anchor.length));
    }

    /// An audience's entry: signed by a device its newest generation admits for an account still a
    /// member, at an anchor that account's log admits (docs/spec/sync/keys.yaml, Generation,
    /// Anchored); entries before its first `Key` are admitted under that key's generation.
    fn audience(&mut self, entry: &Entry, held: &dyn Held) -> Result<(), SealError> {
        let signer = entry.body.signer;
        let anchor = entry
            .body
            .anchor
            .as_ref()
            .ok_or_else(|| SealError::malformed("an audience entry's anchor"))?;
        let newest = self.generations.len().checked_sub(1);
        let account = self.signer(held, &signer, anchor)?;
        match &entry.body.op {
            Op::Add { member, recipient } if member.kind == Kind::Account => {
                let joining = !self.generations.is_empty();
                if joining != recipient.is_some() {
                    return Err(SealError::malformed("an add's recipient"));
                }
                let at = match recipient {
                    Some(recipient) => Some((recipient, wrapped(held, &member.key, recipient)?)),
                    None => None,
                };
                self.add(member)?;
                self.removers.remove(&member.key);
                self.removing.remove(&member.key);
                match account {
                    Some(by) => {
                        self.admissions.insert(member.key, (by, self.length));
                        self.adders.insert(member.key, signer);
                    }
                    None => self.joining.push((member.key, signer, self.length)),
                }
                if let Some((generation, (recipient, at))) = self.generations.last_mut().zip(at) {
                    generation.wrap(&member.key, recipient, at);
                }
            }
            Op::Remove { member } if member.kind == Kind::Account => {
                self.remove(member)?;
                self.adders.remove(&member.key);
                if let Some(by) = account {
                    self.removers.insert(member.key, (signer, by));
                }
                self.removals.insert(member.key, self.length);
                if !self.generations.is_empty() {
                    self.removing.insert(member.key);
                }
            }
            Op::Key {
                id,
                recipient,
                members,
                prev,
            } => self.rekey(
                held,
                (&signer, anchor, account.as_ref()),
                (id, recipient, members),
                prev.as_ref(),
            )?,
            // docs/spec/sync/keys.yaml, Succeeded: only an audience's second entry, signed by its
            // root's signer.
            Op::Succeeds { root, length, tip }
                if self.length == 1
                    && self.pending.first().map(|(first, _)| first) == Some(&signer) =>
            {
                self.succeeds = Some((*root, *length, *tip));
            }
            // docs/spec/sync/keys.yaml, Keyring: no device writes `Named`, so none is admitted.
            _ => return Err(SealError::unadmitted("an audience entry")),
        }
        if let Some(account) = account {
            self.reach(account, anchor);
        }
        if let Some((generation, account)) = newest
            .and_then(|at| self.generations.get_mut(at))
            .zip(account)
        {
            generation.signers.insert(signer, account);
        }
        if self.generations.is_empty() {
            self.pending.push((signer, anchor.clone()));
        }
        Ok(())
    }

    /// An audience's `Key`: a fresh generation wrapped to every member account, its signer's own
    /// account at a generation no newer than the anchor; the first admits every entry before it.
    /// Its recipients are the generation before it's, each member's as it then stood, but those its
    /// filed recipients name afresh, every member new since among them, so a device reads what
    /// changed alone and the commitment covers the whole list (docs/spec/sync/keys.yaml, Staged).
    fn rekey(
        &mut self,
        held: &dyn Held,
        signed: (&[u8; 32], &Anchor, Option<&Digest>),
        key: (&[u8; KEY_ID], &[u8; 32], &Digest),
        prev: Option<&Link>,
    ) -> Result<(), SealError> {
        let (id, recipient, members) = key;
        self.linked(prev)?;
        self.fresh(id, recipient)?;
        let filed = held.recipients(id).ok_or_else(|| SealError::unread(*id))?;
        let before = self
            .generations
            .last()
            .map(|generation| &generation.accounts);
        let mut commitment = Hasher::new(Domain::SEAL_MEMBERS);
        let mut generation = Generation::new(*id, *recipient, 0, prev.cloned());
        let mut rows = filed.iter().peekable();
        let mut last: Option<&Recipient> = None;
        for (account, kind) in &self.members {
            if *kind != Kind::Account {
                continue;
            }
            while let Some(row) = rows.next_if(|row| row.member.key < *account) {
                if last.is_some_and(|last| order(last) >= order(row)) {
                    return Err(SealError::malformed("recipients out of order"));
                }
                last = Some(row);
            }
            let named = rows.next_if(|row| row.member.key == *account);
            if let Some(row) = named {
                if last.is_some_and(|last| order(last) >= order(row)) {
                    return Err(SealError::malformed("recipients out of order"));
                }
                last = Some(row);
            }
            let public = match named.filter(|row| row.member.kind == Kind::Account) {
                Some(row) => row.recipient,
                None => *before
                    .and_then(|before| before.get(account))
                    .ok_or_else(|| SealError::forged("a key's members"))?,
            };
            let at = wrapped(held, account, &public)?;
            commit(
                &mut commitment,
                &Recipient {
                    member: Member {
                        kind: Kind::Account,
                        key: *account,
                    },
                    recipient: public,
                },
            );
            generation.wrap(account, &public, at);
        }
        for row in rows {
            if last.is_some_and(|last| order(last) >= order(row)) {
                return Err(SealError::malformed("recipients out of order"));
            }
            last = Some(row);
        }
        if commitment.finish() != *members {
            return Err(SealError::forged("a key's members"));
        }
        let (by, anchor, account) = signed;
        if let Some(account) = account
            && generation
                .accounts
                .get(account)
                .and_then(|recipient| wrapped_at(held, account, recipient))
                .is_some_and(|wrapped| wrapped.at > u64::from(anchor.length))
        {
            return Err(SealError::unadmitted(
                "a key wrapping its signer's account past its anchor",
            ));
        }
        if self.generations.is_empty() {
            self.first(&mut generation, held, (by, anchor))?;
        }
        self.removing.clear();
        self.push(generation);
        Ok(())
    }

    /// The first `Key`, signed by `signer` at `anchor`, admits every entry before it: each
    /// signer's account at its anchor, and so who admitted each member before it
    /// (docs/spec/sync/keys.yaml, Trusted, Anchored).
    fn first(
        &mut self,
        generation: &mut Generation,
        held: &dyn Held,
        signed: (&[u8; 32], &Anchor),
    ) -> Result<(), SealError> {
        let mut reached = BTreeMap::new();
        let mut admitted = Vec::with_capacity(self.pending.len() + 1);
        for (signer, anchor) in self
            .pending
            .iter()
            .map(|(signer, anchor)| (signer, anchor))
            .chain([signed])
        {
            let account = generation.admitted(held, &self.members, signer, anchor)?;
            anchored(
                held,
                generation,
                reached.get(&account).copied(),
                &account,
                signer,
                anchor,
            )?;
            reached.insert(account, u64::from(anchor.length));
            admitted.push((*signer, account));
        }
        self.reached = reached;
        for (signer, account) in admitted {
            generation.signers.insert(signer, account);
        }
        for (member, signer, at) in &self.joining {
            if let Some(by) = generation.signers.get(signer) {
                self.admissions.insert(*member, (*by, *at));
            }
        }
        self.pending.clear();
        self.joining.clear();
        Ok(())
    }

    /// Refuses a `Key` naming an id or a public half an earlier generation named, or a public
    /// half no wrap reaches (docs/spec/sync/keys.yaml, Strict).
    fn fresh(&self, id: &[u8; KEY_ID], recipient: &[u8; 32]) -> Result<(), SealError> {
        if self.ids.contains_key(id) || self.publics.contains_key(recipient) {
            return Err(SealError::unadmitted("a key an earlier generation named"));
        }
        if !wrappable(recipient) {
            return Err(SealError::unadmitted(
                "a key whose public half no wrap reaches",
            ));
        }
        Ok(())
    }

    fn push(&mut self, generation: Generation) {
        let at = self.generations.len();
        self.ids.insert(generation.id, at);
        self.publics.insert(generation.recipient, at);
        self.generations.push(generation);
    }

    fn add(&mut self, member: &Member) -> Result<(), SealError> {
        if member.kind != Kind::Account && !strong(&member.key) {
            return Err(SealError::unadmitted("a weak member"));
        }
        if self.members.contains_key(&member.key) {
            return Err(SealError::unadmitted("a member added twice"));
        }
        self.members.insert(member.key, member.kind);
        if member.kind == Kind::Device && matches!(self.name, Name::Account { .. }) {
            self.tenure
                .entry(member.key)
                .or_default()
                .push((self.length, u64::MAX));
        }
        if member.kind == Kind::Device
            && let Some(generation) = self.generations.last_mut()
        {
            generation.signers.insert(member.key, self.root);
        }
        Ok(())
    }

    fn remove(&mut self, member: &Member) -> Result<(), SealError> {
        if self.members.get(&member.key) != Some(&member.kind) {
            return Err(SealError::unadmitted("a removal of no member"));
        }
        self.members.remove(&member.key);
        if member.kind == Kind::Device {
            close(&mut self.tenure, &member.key, self.length);
        }
        if self
            .coded
            .as_ref()
            .is_some_and(|coded| coded.key == member.key)
        {
            self.coded = None;
        }
        Ok(())
    }

    fn holds(&self, kind: Kind) -> bool {
        self.members.values().any(|each| *each == kind)
    }

    /// The account's current link: its member and its sealed code, and the generation it is
    /// sealed under (docs/spec/sync/keys.yaml, Linked).
    #[must_use]
    pub const fn coded(&self) -> Option<&Coded> {
        self.coded.as_ref()
    }

    /// Whether a `Reset` is the log's last change of its members no `Key` has followed, before
    /// which it takes no `Linked` (docs/spec/sync/keys.yaml, Linked).
    #[must_use]
    pub const fn unkeyed(&self) -> bool {
        self.unkeyed
    }

    /// Whether the link member `key` has added its one device (docs/spec/sync/keys.yaml, Linked).
    #[must_use]
    pub fn spent(&self, key: &[u8; 32]) -> bool {
        self.spent.contains(key)
    }

    /// The label `device` signed of itself (docs/spec/sync/keys.yaml, Labeled).
    #[must_use]
    pub fn label(&self, device: &[u8; 32]) -> Option<&Labeled> {
        self.labels.get(device)
    }

    fn linked(&self, prev: Option<&Link>) -> Result<(), SealError> {
        if prev.is_some() == self.generations.is_empty() {
            return Err(SealError::malformed("a key's link"));
        }
        Ok(())
    }

    /// Whether this log's root names `name` (docs/spec/sync/keys.yaml, Rooted).
    #[must_use]
    pub fn names(&self, name: &Name) -> bool {
        &self.name == name
    }

    /// The member account whose device admitted `account` to this audience last, by its root or an
    /// `Add`, and that entry's place (docs/spec/sync/keys.yaml, Trusted).
    #[must_use]
    pub fn admitted(&self, account: &Digest) -> Option<(&Digest, u64)> {
        self.admissions.get(account).map(|(by, at)| (by, *at))
    }

    /// The device whose `Add` past the audience's first `Key` admitted `member` last: none for a
    /// member its root, or the entries its first `Key` admits, joined (docs/spec/sync/keys.yaml,
    /// Anchored).
    #[must_use]
    pub fn adder(&self, member: &[u8; 32]) -> Option<&[u8; 32]> {
        self.adders.get(member)
    }

    /// Each member removed past the audience's first `Key` and not added since, with the device
    /// whose `Remove` removed it last and the account that device signed for
    /// (docs/spec/sync/keys.yaml, Anchored).
    pub fn removers(&self) -> impl Iterator<Item = (&[u8; 32], &[u8; 32], &Digest)> + '_ {
        self.removers
            .iter()
            .map(|(member, (device, by))| (member, device, by))
    }

    /// Whether `key` is a device of this account at its tip.
    #[must_use]
    pub fn device(&self, key: &[u8; 32]) -> bool {
        self.members.get(key) == Some(&Kind::Device)
    }

    /// The log this audience succeeds, and the length and tip of it its creator verified
    /// (docs/spec/sync/keys.yaml, Succeeded).
    #[must_use]
    pub const fn succeeds(&self) -> Option<&(Digest, u32, Digest)> {
        self.succeeds.as_ref()
    }

    /// The member account the device `signer` signs for under the newest generation.
    #[must_use]
    pub fn signs_for(&self, held: &dyn Held, signer: &[u8; 32]) -> Option<Digest> {
        self.generations.last()?.account(held, signer)
    }

    /// Whether this audience removed a member past its newest `Key` whom no generation is re-keyed
    /// past yet, so nothing seals to it until one is (docs/spec/sync/keys.yaml, Generation).
    #[must_use]
    pub fn removing(&self) -> bool {
        !self.removing.is_empty()
    }

    /// The recipient the newest generation wraps each member account at, which a fresh one files
    /// only where it differs (docs/spec/sync/keys.yaml, Staged).
    #[must_use]
    pub fn wrapped(&self, account: &Digest) -> Option<&[u8; 32]> {
        self.generations.last()?.accounts.get(account)
    }

    /// Every device this account's log ever held.
    pub fn devices(&self) -> impl Iterator<Item = &[u8; 32]> + '_ {
        self.tenure.keys()
    }

    /// The place of this audience's last `Remove` of `member`.
    #[must_use]
    pub fn removed(&self, member: &Digest) -> Option<u64> {
        self.removals.get(member).copied()
    }

    /// The link of the generation `at` to the one before it: the earlier secret sealed under it.
    #[must_use]
    pub fn link(&self, at: u32) -> Option<&Link> {
        self.generations
            .get(usize::try_from(at).ok()?)?
            .link
            .as_ref()
    }

    /// The ordinal of the newest generation, the one a value seals under.
    #[must_use]
    pub fn newest(&self) -> Option<u32> {
        u32::try_from(self.generations.len().checked_sub(1)?).ok()
    }

    /// Refuses sealing to this keyring for a row of `name` unless it names that row, its first
    /// `Key` has admitted the entries before it, and it admits `account`
    /// (docs/spec/sync/keys.yaml, Rooted).
    ///
    /// # Errors
    /// A keyring named for another row, one with no key, or one that does not admit the account.
    pub fn rooted(&self, name: &Name, account: &Digest) -> Result<(), SealError> {
        if self.generations.is_empty() {
            return Err(SealError::unadmitted("a keyring with no key"));
        }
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

    /// How many members the log holds at the tip.
    #[must_use]
    pub fn count(&self) -> usize {
        self.members.len()
    }

    /// The members at the tip, in key order, which a `Key` of an account's log commits to.
    pub fn members(&self) -> impl Iterator<Item = Member> + '_ {
        self.members.iter().map(|(key, kind)| Member {
            kind: *kind,
            key: *key,
        })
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

    /// The ordinal among the log's `Key` entries of the generation `id`.
    #[must_use]
    pub fn ordinal(&self, id: &[u8; KEY_ID]) -> Option<u32> {
        u32::try_from(*self.ids.get(id)?).ok()
    }

    /// The public half of `account`'s generation that the audience's generation `id` is wrapped
    /// to, as its verified `Key` or a signed `Add` names it (docs/spec/sync/keys.yaml, Recipient).
    #[must_use]
    pub fn recipient(&self, id: &[u8; KEY_ID], account: &Digest) -> Option<&[u8; 32]> {
        self.generations
            .get(*self.ids.get(id)?)?
            .accounts
            .get(account)
    }

    /// The generation an envelope names by its ordinal among the log's `Key` entries: its id and
    /// public half (docs/spec/fields/sealed.yaml, Envelope).
    #[must_use]
    pub fn generation(&self, at: u32) -> Option<(&[u8; KEY_ID], &[u8; 32])> {
        let generation = self.generations.get(usize::try_from(at).ok()?)?;
        Some((&generation.id, &generation.recipient))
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
    /// under that generation, a device it admits (docs/spec/sync/keys.yaml, Sender).
    ///
    /// # Errors
    /// A record whose signature fails, whose signer is not admitted, or whose wrap does not open.
    pub fn sender(
        &self,
        held: &dyn Held,
        generation: (&Key, &Holder),
        id: &[u8; KEY_ID],
        record: &Sender,
    ) -> Result<Key, SealError> {
        let (key, holder) = generation;
        let admits = self
            .ids
            .get(key.id())
            .and_then(|at| self.generations.get(*at))
            .ok_or_else(|| SealError::unadmitted("a sender record of no generation"))?;
        verify(
            &record.signer,
            &sender_message(&self.root, key.id(), id, &record.writer, &record.wrap)?,
            &record.signature,
        )?;
        if !admits.admits(held, &record.signer) {
            return Err(SealError::forged("a sender record's signer"));
        }
        unwrap(holder, &self.root, id, &record.wrap)
    }
}

/// docs/spec/sync/keys.yaml, Anchored: an audience entry `signer` signed for `account` names a
/// prefix of that account's log in which it is a device, never shorter than the place of the
/// account generation `generation` is wrapped at, nor than the length an earlier entry's anchor of
/// that account `reached`.
fn anchored(
    held: &dyn Held,
    generation: &Generation,
    reached: Option<u64>,
    account: &Digest,
    signer: &[u8; 32],
    anchor: &Anchor,
) -> Result<(), SealError> {
    let log = held
        .account(account)
        .filter(|log| log.root == *account)
        .ok_or_else(|| SealError::unadmitted("an audience entry's signer"))?;
    log.anchors(anchor, signer)?;
    let length = u64::from(anchor.length);
    let keyed = generation
        .accounts
        .get(account)
        .and_then(|recipient| wrapped_at(held, account, recipient))
        .map_or_default(|wrapped| wrapped.at);
    if length < keyed || reached.is_some_and(|reached| length < reached) {
        return Err(SealError::unadmitted(
            "an anchor behind its account's place in the log",
        ));
    }
    Ok(())
}

/// Ends `device`'s current span of membership at `place`.
fn close(tenure: &mut BTreeMap<[u8; 32], Vec<(u64, u64)>>, device: &[u8; 32], place: u64) {
    if let Some(span) = tenure
        .get_mut(device)
        .and_then(|spans| spans.last_mut())
        .filter(|span| span.1 == u64::MAX)
    {
        span.1 = place;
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
    writer: &[u8; 16],
    wrap: &Wrap,
) -> Result<Message, SealError> {
    let mut hash = Hasher::new(Domain::SEAL_WRAP);
    hash.fixed(&wrap.enc).fixed(&wrap.sealed);
    let wrapped = hash.finish();
    Message::new(SIGNED_SENDER, &mut |out| {
        out.raw(root);
        out.raw(generation);
        out.raw(sender);
        out.raw(writer);
        out.raw(&wrapped);
    })
}

impl Entry {
    /// An entry `device` signs at `prev`, its op's names bounded: an audience's anchored to the
    /// device's account log as it holds it, an account's anchored to none
    /// (docs/spec/sync/keys.yaml, Anchored).
    ///
    /// # Errors
    /// A name past Convex's bounds, `limitExceeded`.
    pub fn signed(
        device: &Device,
        prev: Digest,
        anchor: Option<Anchor>,
        op: Op,
    ) -> Result<Self, SealError> {
        bounded(&op)?;
        let body = Body {
            prev,
            signer: device.key(),
            anchor,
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

    /// Verifies the entry's signature strictly, by the signer its body names
    /// (docs/spec/sync/keys.yaml, Strict).
    ///
    /// # Errors
    /// A signature that does not verify.
    pub fn check(&self) -> Result<(), SealError> {
        verify(
            &self.body.signer,
            &Message::new(SIGNED_ENTRY, &mut |out| self.body.encode(out))?,
            &self.signature,
        )
    }

    /// Whether the device its body names signed it, a strict verifier admitting it or not: what
    /// holds a refused entry against its signer (docs/spec/sync/keys.yaml, Split).
    #[must_use]
    pub fn authored(&self) -> bool {
        Message::new(SIGNED_ENTRY, &mut |out| self.body.encode(out))
            .is_ok_and(|message| authored(&self.body.signer, &message, &self.signature))
    }
}

impl Sender {
    /// The sender record `device` signs for the sender key its `writer` drew for `generation` of
    /// the keyring `root`: the key wrapped to the generation's public half, naming the writer whose
    /// log rows it seals (docs/spec/sync/keys.yaml, Sender).
    ///
    /// # Errors
    /// A generation public half that is not a key.
    pub fn signed(
        device: &Device,
        entropy: &mut Entropy,
        root: &Digest,
        generation: (&[u8; KEY_ID], &[u8; 32]),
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

    /// The bytes it takes in a row, from its layout.
    #[must_use]
    pub fn size(&self) -> usize {
        let mut out = Writer::measure();
        self.encode(&mut out);
        out.size()
    }
}
