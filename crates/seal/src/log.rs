use std::collections::{BTreeMap, BTreeSet};

use value::{Digest, Domain, Hasher, Limits, Writer};

use crate::invite::proves;
use crate::key::{KEY_ID, authored, strong, verify};
use crate::layout::{Anchor, Body, Entry, Kind, Link, Member, Name, Op, Public, Sender, Wrap};
use crate::suite::{self, Suite, named};
use crate::text::Fingerprint;
use crate::{Device, Entropy, Holder, Key, Message, SealError, unwrap, wrap};

/// docs/spec/sync/seal.yaml, Domains, Entries; docs/spec/sync/keys.yaml, Keyring
const SIGNED_ENTRY: &[u8] = b"convex-embedded/seal/signed-entry\0";
const SIGNED_SENDER: &[u8] = b"convex-embedded/seal/signed-sender\0";

/// docs/spec/sync/seal.yaml, Entries
#[derive(Clone, Debug, PartialEq)]
pub struct Recipient {
    pub member: Member,
    pub recipient: [u8; 32],
}

/// docs/spec/sync/seal.yaml, Verifier
pub trait Held {
    fn account(&self, root: &Digest) -> Option<&Log>;
    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Staged
    fn recipients(&self, key: &[u8; KEY_ID]) -> Option<&[Recipient]>;
    /// docs/spec/sync/seal.yaml, Verifier
    fn holders(&self, device: &[u8; 32]) -> Vec<Digest>;
    /// docs/spec/sync/seal.yaml, Verifier
    fn anchored(&self, tip: &Digest) -> Option<&Log>;
    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Anchored
    fn read(&self, root: &Digest) -> bool;
    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Reappended
    fn reappends(&self, _from: &Anchor) -> Option<(&Op, &Digest)> {
        None
    }
    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Reappended
    fn skips(&self, _after: u64, _before: u64, _names: &dyn Fn(&Member) -> bool) -> bool {
        false
    }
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

/// docs/spec/sync/seal.yaml, Spans; docs/spec/sync/keys.yaml, Sender
struct Span {
    until: usize,
    recipient: [u8; 32],
}

/// docs/spec/sync/seal.yaml, Spans; docs/spec/sync/keys.yaml, Split
#[derive(Clone, Copy)]
enum Audience<'a> {
    Held(&'a Log, usize),
    Fresh(&'a [Wrapped]),
}

/// docs/spec/sync/seal.yaml, Spans; docs/spec/sync/keys.yaml, Staged
struct Wrapped {
    account: Digest,
    recipient: [u8; 32],
    named: bool,
}

impl<'a> Audience<'a> {
    fn get(self, account: &Digest) -> Option<&'a [u8; 32]> {
        match self {
            Self::Held(log, at) => log.wrap(at, account),
            Self::Fresh(rows) => rows
                .binary_search_by(|row| row.account.cmp(account))
                .ok()
                .and_then(|place| rows.get(place))
                .map(|row| &row.recipient),
        }
    }

    /// docs/spec/sync/seal.yaml, Spans
    fn signed(self, signer: &[u8; 32]) -> Option<&'a Digest> {
        match self {
            Self::Held(log, at) => log.signed.get(&(*signer, at)),
            Self::Fresh(_) => None,
        }
    }

    /// docs/spec/sync/seal.yaml, Spans
    fn behind(self, held: &dyn Held, length: u64) -> Option<Digest> {
        match self {
            Self::Held(log, at) => short(
                held,
                log.wraps
                    .iter()
                    .filter(|((_, from), span)| *from <= at && at < span.until)
                    .map(|((account, _), _)| account),
                length,
            ),
            Self::Fresh(rows) => short(held, rows.iter().map(|row| &row.account), length),
        }
    }

    /// docs/spec/sync/seal.yaml, Spans; docs/spec/sync/keys.yaml, Anchored
    fn admitted(
        self,
        held: &dyn Held,
        members: &BTreeMap<[u8; 32], Kind>,
        signer: &[u8; 32],
        anchor: &Anchor,
    ) -> Result<Digest, SealError> {
        let Some(account) = held.anchored(&anchor.tip).map(|log| log.root) else {
            return Err(self.behind(held, u64::from(anchor.length)).map_or_else(
                || SealError::unadmitted("an anchor no member's log holds"),
                SealError::behind,
            ));
        };
        let recipient = self
            .get(&account)
            .ok_or_else(|| SealError::unadmitted("an audience entry's signer"))?;
        let (log, at) = wrapped(held, &account, recipient)?;
        if members.get(&account) != Some(&Kind::Account)
            || !(log.signs(at, signer) || self.signed(signer) == Some(&account))
        {
            return Err(SealError::unadmitted("an audience entry's signer"));
        }
        Ok(account)
    }
}

/// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Anchored
fn short<'a>(
    held: &dyn Held,
    mut accounts: impl Iterator<Item = &'a Digest>,
    length: u64,
) -> Option<Digest> {
    accounts
        .find(|account| {
            !held.read(account) && held.account(account).is_some_and(|log| log.length < length)
        })
        .copied()
}

/// docs/spec/sync/seal.yaml, Spans; docs/spec/sync/keys.yaml, Recipient, Anchored
fn wrapped<'h>(
    held: &'h dyn Held,
    account: &Digest,
    recipient: &[u8; 32],
) -> Result<(&'h Log, usize), SealError> {
    match wrapped_at(held, account, recipient) {
        Some(generation) => Ok(generation),
        None if held.read(account) => Err(SealError::unadmitted(
            "a recipient no generation of its account's log names",
        )),
        None => Err(SealError::behind(*account)),
    }
}

/// docs/spec/sync/seal.yaml, Spans
fn wrapped_at<'h>(
    held: &'h dyn Held,
    account: &Digest,
    recipient: &[u8; 32],
) -> Option<(&'h Log, usize)> {
    let log = held.account(account).filter(|log| &log.root == account)?;
    log.publics.get(recipient).map(|at| (log, *at))
}

/// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Invited
struct Invite {
    key: [u8; 32],
    recipient: [u8; 32],
    at: u64,
    by: Digest,
    signer: [u8; 32],
    /// docs/spec/sync/keys.yaml, Invited, Trusted
    voided: Option<u64>,
    /// docs/spec/sync/keys.yaml, Trusted
    entry: Digest,
}

impl Invite {
    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Invited
    fn unheld(&self, held: &dyn Held, inviter: &Anchor) -> Result<bool, SealError> {
        let log = held
            .account(&self.by)
            .filter(|log| log.root == self.by)
            .ok_or_else(|| SealError::behind(self.by))?;
        match log.anchors(held, inviter, &self.signer) {
            Ok(()) => Ok(false),
            Err(SealError::Unadmitted(_)) => Ok(true),
            Err(error) => Err(error),
        }
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Anchored
    fn dropped(&self, held: &dyn Held) -> bool {
        held.account(&self.by)
            .is_some_and(|log| log.root == self.by && !log.device(&self.signer))
    }
}

/// docs/spec/sync/seal.yaml, Verifier
pub struct Log {
    root: Digest,
    name: Name,
    tip: Digest,
    length: u64,
    members: BTreeMap<[u8; 32], Kind>,
    generations: Vec<Generation>,
    /// docs/spec/sync/seal.yaml, Verifier
    ids: BTreeMap<[u8; KEY_ID], usize>,
    publics: BTreeMap<[u8; 32], usize>,
    /// docs/spec/sync/seal.yaml, Published
    published: BTreeMap<[u8; 32], Public>,
    /// docs/spec/sync/seal.yaml, Published
    recipients: BTreeMap<[u8; 32], [u8; 32]>,
    spent: BTreeSet<[u8; 32]>,
    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Generation, Recipient
    wraps: BTreeMap<(Digest, usize), Span>,
    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Generation
    signed: BTreeMap<([u8; 32], usize), Digest>,
    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Anchored
    tips: Vec<Digest>,
    tenure: BTreeMap<[u8; 32], Vec<(u64, u64)>>,
    /// docs/spec/sync/seal.yaml, Verifier
    keys: Keys,
    pins: BTreeSet<Digest>,
    /// docs/spec/sync/keys.yaml, Trusted
    joined: Vec<Joined>,
    /// docs/spec/sync/seal.yaml, Verifier
    pending: Vec<([u8; 32], Anchor)>,
    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Anchored
    reached: BTreeMap<Digest, u64>,
    /// docs/spec/sync/seal.yaml, Verifier
    joining: Vec<(Digest, [u8; 32], u64, Vec<Digest>)>,
    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Trusted
    admissions: BTreeMap<Digest, Admission>,
    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Anchored
    removers: BTreeMap<[u8; 32], ([u8; 32], Digest)>,
    /// docs/spec/sync/keys.yaml, Anchored
    cleaned: BTreeMap<Digest, u64>,
    /// docs/spec/sync/keys.yaml, Anchored
    expelled: BTreeMap<[u8; 32], u64>,
    /// docs/spec/sync/seal.yaml, Verifier
    removals: BTreeMap<Digest, u64>,
    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Sealer
    sealers: BTreeMap<(Digest, usize), Span>,
    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Generation
    removing: BTreeSet<Digest>,
    /// docs/spec/sync/keys.yaml, Staged
    unfiled: BTreeSet<[u8; KEY_ID]>,
    /// docs/spec/sync/keys.yaml, Staged
    #[cfg(feature = "counters")]
    rebuilt: u64,
    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Succeeded
    succeeds: Option<Succession>,
    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Reappended
    reappended: u64,
    /// docs/spec/sync/seal.yaml, Verifier
    labels: BTreeMap<[u8; 32], Labeled>,
    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Approved
    approvals: BTreeMap<[u8; 32], [u8; 32]>,
    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Approved
    signers: BTreeSet<[u8; 32]>,
    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Invited
    invites: BTreeMap<Digest, Invite>,
    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Trusted, Added
    bases: BTreeMap<Digest, Vec<Digest>>,
    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Generation
    named: BTreeMap<Digest, [u8; 32]>,
    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Anchored
    entered: BTreeMap<Digest, ([u8; 32], Digest)>,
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

/// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Succeeded
#[derive(Clone, Copy)]
pub struct Succession {
    pub root: Digest,
    pub length: u32,
    pub tip: Digest,
    pub successions: u32,
    pub generations: u32,
}

/// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Trusted
struct Admission {
    by: Digest,
    at: u64,
    invite: Option<Digest>,
}

impl Admission {
    const fn added(by: Digest, at: u64) -> Self {
        Self {
            by,
            at,
            invite: None,
        }
    }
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
    pub fn verify(entries: &[Entry], held: &dyn Held) -> Result<Self, SealError> {
        let first = entries
            .first()
            .ok_or_else(|| SealError::malformed("an empty log"))?;
        let mut log = Self::open(first)?;
        log.extend(entries, held)?;
        Ok(log)
    }

    /// docs/spec/sync/seal.yaml, Verifier
    pub fn open(first: &Entry) -> Result<Self, SealError> {
        let Op::Root {
            name,
            member,
            public,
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
        let mut pending = Vec::new();
        let mut joining = Vec::new();
        let mut tenure = BTreeMap::new();
        let mut signers = BTreeSet::new();
        match (name, member.kind, &first.body.anchor, public) {
            (Name::Account { .. }, Kind::Device, None, Some(_))
                if first.body.signer == member.key =>
            {
                tenure.insert(member.key, vec![(0, u64::MAX)]);
                signers.insert(member.key);
            }
            (Name::Row { .. }, Kind::Account, Some(anchor), None) => {
                pending.push((first.body.signer, anchor.clone()));
                joining.push((member.key, first.body.signer, 0, Vec::new()));
            }
            _ => return Err(SealError::unadmitted("a root its signer may not make")),
        }
        if !strong(&first.body.signer) {
            return Err(SealError::unadmitted("a weak signer"));
        }
        let root = first.digest()?;
        let tips = vec![root];
        let mut log = Self {
            root,
            name: name.clone(),
            tip: root,
            length: 1,
            members: BTreeMap::from([(member.key, member.kind)]),
            generations: Vec::new(),
            unfiled: BTreeSet::new(),
            #[cfg(feature = "counters")]
            rebuilt: 0,
            ids: BTreeMap::new(),
            publics: BTreeMap::new(),
            published: BTreeMap::new(),
            recipients: BTreeMap::new(),
            spent: BTreeSet::new(),
            wraps: BTreeMap::new(),
            signed: BTreeMap::new(),
            tips,
            tenure,
            keys: Keys::Unkeyed,
            pins: BTreeSet::new(),
            joined: Vec::new(),
            pending,
            reached: BTreeMap::new(),
            joining,
            admissions: BTreeMap::new(),
            removers: BTreeMap::new(),
            cleaned: BTreeMap::new(),
            expelled: BTreeMap::new(),
            removals: BTreeMap::new(),
            sealers: BTreeMap::new(),
            removing: BTreeSet::new(),
            succeeds: None,
            reappended: 0,
            labels: BTreeMap::new(),
            approvals: BTreeMap::new(),
            signers,
            invites: BTreeMap::new(),
            bases: BTreeMap::new(),
            named: BTreeMap::new(),
            entered: BTreeMap::new(),
        };
        if let Some(public) = public {
            let name = reaches(public)?;
            log.publish(member.key, name, public);
        }
        Ok(log)
    }

    /// docs/spec/sync/keys.yaml, Staged
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn rebuilt(&self) -> u64 {
        self.rebuilt
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Split
    pub fn extend(&mut self, answer: &[Entry], held: &dyn Held) -> Result<(), SealError> {
        let kept = usize::try_from(self.length).map_err(|_| SealError::split())?;
        let tip = answer
            .get(kept.wrapping_sub(1))
            .ok_or_else(SealError::split)?
            .digest()?;
        if tip != self.tip {
            return Err(SealError::split());
        }
        self.root_admitted(held)?;
        for entry in &answer[kept..] {
            self.append(entry, held)?;
        }
        Ok(())
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Generation
    fn root_admitted(&mut self, held: &dyn Held) -> Result<(), SealError> {
        if !matches!(self.name, Name::Row { keyed: false, .. }) || self.pending.is_empty() {
            return Ok(());
        }
        let mut admitted = BTreeMap::new();
        for (signer, anchor) in &self.pending {
            let account = self.keyless(held, signer, anchor)?;
            admitted.insert(*signer, (account, anchor.clone()));
        }
        for (signer, (account, anchor)) in admitted {
            self.reach(account, &anchor);
            self.signed.insert((signer, 0), account);
            for (member, _, at, _) in self.joining.iter().filter(|joining| joining.1 == signer) {
                self.admissions
                    .insert(*member, Admission::added(account, *at));
            }
        }
        self.pending.clear();
        self.joining.clear();
        Ok(())
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Split
    fn append(&mut self, entry: &Entry, held: &dyn Held) -> Result<(), SealError> {
        if entry.body.prev != self.tip {
            return Err(SealError::unadmitted("an entry out of place"));
        }
        bounded(&entry.body.op)?;
        entry.check()?;
        let tip = entry.digest()?;
        match self.name {
            Name::Account { .. } => {
                if entry.body.anchor.is_some() || entry.body.from.is_some() {
                    return Err(SealError::malformed("an account entry's anchor"));
                }
                self.own(entry)?;
                if self.members.get(&entry.body.signer) == Some(&Kind::Device) {
                    self.signers.insert(entry.body.signer);
                }
                self.tips.push(tip);
            }
            Name::Row { .. } => {
                self.audience(entry, &tip, held)?;
                self.tips.push(tip);
            }
        }
        self.tip = tip;
        self.length += 1;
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
                    recipient: None,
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
                    recipient: None,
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
                if member.kind == Kind::Device && member.key != signer =>
            {
                let place = self.length;
                self.remove(member)?;
                self.expelled.insert(signer, place);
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
                    members,
                    prev,
                },
                Kind::Device,
            ) => self.rotate(id, recipient, members, prev.as_ref())?,
            (Op::Pin { root }, Kind::Device) => {
                self.pins.insert(*root);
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

    /// docs/spec/sync/seal.yaml, Verifier
    fn reset(&mut self, signer: &[u8; 32], keep: &[u8; 32]) -> Result<(), SealError> {
        if !strong(keep) || keep == signer {
            return Err(SealError::unadmitted("a reset's kept device"));
        }
        let place = self.length;
        for (key, kind) in &self.members {
            if *kind == Kind::Device && key != keep {
                close(&mut self.tenure, key, place);
                self.expelled.insert(*keep, place);
            }
        }
        if self.members.get(keep) != Some(&Kind::Device) {
            self.tenure
                .entry(*keep)
                .or_default()
                .push((place, u64::MAX));
        }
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
        members: &Digest,
        prev: Option<&Link>,
    ) -> Result<(), SealError> {
        self.linked(prev)?;
        let name = self.fresh(id, recipient)?;
        let mut commitment = Hasher::new(Domain::SEAL_MEMBERS);
        for (key, kind) in &self.members {
            commit(
                &mut commitment,
                &Recipient {
                    member: Member {
                        kind: *kind,
                        key: *key,
                    },
                    recipient: *self
                        .recipients
                        .get(key)
                        .ok_or_else(|| SealError::unadmitted("a member with no public"))?,
                },
            );
        }
        if commitment.finish() != *members {
            return Err(SealError::forged("a key's members"));
        }
        if !self.keys.keyed() {
            self.keys = Keys::Keyed(None);
        }
        self.push(
            Generation {
                id: *id,
                recipient: name,
                at: self.length + 1,
                link: prev.cloned(),
            },
            recipient,
        );
        Ok(())
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Generation
    fn signer(
        &self,
        held: &dyn Held,
        signer: &[u8; 32],
        anchor: &Anchor,
    ) -> Result<Option<Digest>, SealError> {
        let Some(newest) = self.generations.len().checked_sub(1) else {
            return Ok(None);
        };
        let audience = Audience::Held(self, newest);
        let account = audience.admitted(held, &self.members, signer, anchor)?;
        let reached = self.reached.get(&account).copied();
        anchored(held, audience, reached, &account, signer, anchor)?;
        Ok(Some(account))
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Anchored
    fn anchors(
        &self,
        held: &dyn Held,
        anchor: &Anchor,
        device: &[u8; 32],
    ) -> Result<(), SealError> {
        let length = u64::from(anchor.length);
        if length > self.length && !held.read(&self.root) {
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

    /// docs/spec/sync/seal.yaml, Verifier
    #[must_use]
    pub fn digests(&self) -> &[Digest] {
        &self.tips
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Anchored
    #[must_use]
    pub fn keyed(&self, recipient: &[u8; 32]) -> Option<u64> {
        let at = self.publics.get(recipient)?;
        self.generations.get(*at).map(|generation| generation.at)
    }

    /// docs/spec/sync/seal.yaml, Verifier
    #[must_use]
    pub fn reached(&self, account: &Digest) -> Option<u64> {
        self.reached.get(account).copied()
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Anchored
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

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Generation, Anchored
    #[expect(
        clippy::too_many_lines,
        reason = "one arm per op an audience's log holds"
    )]
    fn audience(&mut self, entry: &Entry, tip: &Digest, held: &dyn Held) -> Result<(), SealError> {
        let signer = entry.body.signer;
        let anchor = entry
            .body
            .anchor
            .as_ref()
            .ok_or_else(|| SealError::malformed("an audience entry's anchor"))?;
        let reappended = self.reappends(entry, held)?;
        let newest = self.generations.len().checked_sub(1);
        // docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Invited
        let account = match &entry.body.op {
            Op::Invited { .. } => None,
            _ => self.signer(held, &signer, anchor)?,
        };
        // docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Generation
        let keyless = match &self.name {
            Name::Row { keyed: true, .. } | Name::Account { .. } => false,
            Name::Row { keyed: false, .. } if Self::keyed_form(&entry.body.op) => {
                return Err(SealError::unadmitted("a keyed entry in a keyless audience"));
            }
            Name::Row { keyed: false, .. } => {
                newest.is_none()
                    && matches!(
                        &entry.body.op,
                        Op::Add {
                            recipient: Some(_),
                            ..
                        } | Op::Invite { .. }
                            | Op::Anchor
                            | Op::Remove { .. }
                    )
            }
        };
        let account = if keyless {
            Some(self.keyless(held, &signer, anchor)?)
        } else {
            account
        };
        match &entry.body.op {
            Op::Add {
                member,
                recipient,
                via,
                public: None,
            } if member.kind == Kind::Account => {
                let joining = !self.generations.is_empty();
                if joining != recipient.is_some() && !keyless {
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
                        self.admissions
                            .insert(member.key, Admission::added(by, self.length));
                        self.entered.insert(member.key, (signer, by));
                        based(&mut self.bases, member.key, by, via);
                    }
                    None => self
                        .joining
                        .push((member.key, signer, self.length, via.clone())),
                }
                if let Some((recipient, _)) = at.filter(|_| keyless) {
                    self.named.insert(member.key, *recipient);
                }
                if let Some((newest, (recipient, _))) = newest.zip(at) {
                    self.wrap_to(newest, member.key, *recipient);
                }
            }
            // docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Invited
            Op::Invite { key, recipient } => {
                let by = account.ok_or_else(|| SealError::unadmitted("an invite of no member"))?;
                if !strong(key) {
                    return Err(SealError::unadmitted("an invite's keys"));
                }
                let name = reaches(recipient)?;
                self.published.insert(name, recipient.clone());
                // docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Reappended
                self.invites.insert(
                    entry.body.from.as_ref().map_or(*tip, |from| from.tip),
                    Invite {
                        key: *key,
                        recipient: name,
                        at: self.length,
                        by,
                        signer,
                        voided: None,
                        entry: *tip,
                    },
                );
            }
            Op::Invited {
                member,
                recipient,
                invite,
                proof,
                inviter,
            } => self.invited(
                held,
                (&signer, anchor),
                (member, recipient),
                (invite, inviter),
                proof,
            )?,
            // docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Anchored
            Op::Anchor => {
                if let (true, Some(by)) = (keyless, account) {
                    self.reanchor(held, &by, anchor);
                }
            }
            // docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Sealer
            Op::Add {
                member,
                recipient: Some(recipient),
                public: None,
                ..
            } if member.kind == Kind::Sealer => {
                let (Some(newest), Some(by)) = (newest, account) else {
                    return Err(SealError::unadmitted("a sealer before the first key"));
                };
                wrapped(held, &member.key, recipient)?;
                self.add(member)?;
                self.admissions
                    .insert(member.key, Admission::added(by, self.length));
                self.sealers.insert(
                    (member.key, newest),
                    Span {
                        until: usize::MAX,
                        recipient: *recipient,
                    },
                );
            }
            Op::Remove { member } if member.kind == Kind::Sealer => {
                self.remove(member)?;
                let until = self.generations.len();
                if let Some((_, span)) = self
                    .sealers
                    .range_mut((member.key, 0)..=(member.key, usize::MAX))
                    .next_back()
                {
                    span.until = until;
                }
                self.removals.insert(member.key, self.length);
                self.removing.insert(member.key);
            }
            Op::Remove { member } if member.kind == Kind::Account => {
                self.remove(member)?;
                if let Some(admission) = self.admissions.get_mut(&member.key) {
                    admission.invite = None;
                }
                self.named.remove(&member.key);
                self.entered.remove(&member.key);
                // docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Invited
                for invite in self.invites.values_mut() {
                    invite.voided.get_or_insert(self.length);
                }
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
            // docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Succeeded
            Op::Succeeds {
                root,
                length,
                tip,
                successions,
                generations,
            } if self.length == 1
                && self.pending.first().map(|(first, _)| first) == Some(&signer) =>
            {
                self.succeeds = Some(Succession {
                    root: *root,
                    length: *length,
                    tip: *tip,
                    successions: *successions,
                    generations: *generations,
                });
            }
            // docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Keyring
            _ => return Err(SealError::unadmitted("an audience entry")),
        }
        if let Some(account) = account {
            self.reach(account, anchor);
        }
        if let Some(reappended) = reappended {
            self.reappended = reappended;
        }
        if let Some((newest, account)) = newest.zip(account) {
            self.signed.insert((signer, newest), account);
        }
        if self.generations.is_empty() && !keyless && !matches!(entry.body.op, Op::Invited { .. }) {
            self.pending.push((signer, anchor.clone()));
        }
        Ok(())
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Generation
    const fn keyed_form(op: &Op) -> bool {
        matches!(
            op,
            Op::Key { .. }
                | Op::Add {
                    member: Member {
                        kind: Kind::Account,
                        ..
                    },
                    recipient: None,
                    ..
                }
        )
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Reappended
    fn reappends(&self, entry: &Entry, held: &dyn Held) -> Result<Option<u64>, SealError> {
        let Some(from) = &entry.body.from else {
            return Ok(None);
        };
        let length = u64::from(from.length);
        let Some(succeeds) = self.succeeds else {
            return Err(SealError::unadmitted("a re-appended entry out of place"));
        };
        let cursor = u64::from(succeeds.length).max(self.reappended);
        let carried = matches!(
            entry.body.op,
            Op::Add { .. } | Op::Remove { .. } | Op::Key { .. } | Op::Invite { .. }
        );
        if !carried || length <= cursor {
            return Err(SealError::unadmitted("a re-appended entry out of place"));
        }
        if held.skips(cursor, length, &|member| {
            self.members.contains_key(&member.key)
        }) {
            return Err(SealError::unadmitted(
                "a re-append past a removal of a member it names",
            ));
        }
        if let Some((was, tip)) = held.reappends(from)
            && (*tip != from.tip || !carries(was, &entry.body.op))
        {
            return Err(SealError::unadmitted(
                "a re-append of no entry the succeeded log holds",
            ));
        }
        Ok(Some(length))
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Generation, Anchored
    fn keyless(
        &self,
        held: &dyn Held,
        signer: &[u8; 32],
        anchor: &Anchor,
    ) -> Result<Digest, SealError> {
        let Some(log) = held.anchored(&anchor.tip) else {
            let accounts = (self.members.iter())
                .filter(|(_, kind)| **kind == Kind::Account)
                .map(|(account, _)| account);
            return Err(short(held, accounts, u64::from(anchor.length)).map_or_else(
                || SealError::unadmitted("an anchor no member's log holds"),
                SealError::behind,
            ));
        };
        let account = log.root;
        if self.members.get(&account) != Some(&Kind::Account) {
            return Err(SealError::unadmitted("an audience entry's signer"));
        }
        log.anchors(held, anchor, signer)?;
        if self
            .reached
            .get(&account)
            .is_some_and(|reached| u64::from(anchor.length) < *reached)
        {
            return Err(SealError::unadmitted(
                "an anchor behind its account's place in the log",
            ));
        }
        Ok(account)
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Invited
    fn invited(
        &mut self,
        held: &dyn Held,
        by: (&[u8; 32], &Anchor),
        joining: (&Digest, &[u8; 32]),
        (invite, inviter): (&Digest, &Anchor),
        proof: &[u8; 64],
    ) -> Result<(), SealError> {
        let (signer, anchor) = by;
        let (member, recipient) = joining;
        let log = held
            .anchored(&anchor.tip)
            .filter(|log| log.root == *member)
            .ok_or_else(|| {
                short(held, std::iter::once(member), u64::from(anchor.length)).map_or_else(
                    || SealError::unadmitted("an invited entry anchored outside its account"),
                    SealError::behind,
                )
            })?;
        log.anchors(held, anchor, signer)?;
        let held_invite = self
            .invites
            .get(invite)
            .filter(|held| held.voided.is_none())
            .ok_or_else(|| SealError::unadmitted("a join of no live invite"))?;
        if !proves(&held_invite.key, proof, invite, member) {
            return Err(SealError::forged("a join's proof"));
        }
        let by = held_invite.by;
        // docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Invited
        if self
            .reached
            .get(&by)
            .is_some_and(|reached| u64::from(inviter.length) < *reached)
        {
            return Err(SealError::unadmitted(
                "an invited entry anchored before what its audience reached of the inviter",
            ));
        }
        if held_invite.unheld(held, inviter)? {
            return Err(SealError::unadmitted(
                "a join of an invite its inviter's log no longer held the signer of",
            ));
        }
        wrapped(held, member, recipient)?;
        self.add(&Member {
            kind: Kind::Account,
            key: *member,
        })?;
        if let Some(held) = self.invites.get_mut(invite) {
            held.voided.get_or_insert(self.length);
        }
        self.removers.remove(member);
        self.removing.remove(member);
        self.admissions.insert(
            *member,
            Admission {
                by,
                at: self.length,
                invite: Some(*invite),
            },
        );
        self.entered.insert(*member, (*signer, *member));
        self.bases.insert(*member, vec![by]);
        match self.generations.len().checked_sub(1) {
            Some(newest) => self.wrap_to(newest, *member, *recipient),
            None => {
                self.named.insert(*member, *recipient);
            }
        }
        self.reach(*member, anchor);
        Ok(())
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Anchored
    fn reanchor(&mut self, held: &dyn Held, by: &Digest, anchor: &Anchor) {
        let Some(log) = held.account(by).filter(|log| log.root == *by) else {
            return;
        };
        self.cleaned.insert(*by, u64::from(anchor.length));
        for member in self.voided(held, by, anchor) {
            self.members.remove(&member);
            self.entered.remove(&member);
            self.named.remove(&member);
            self.bases.remove(&member);
            self.admissions.remove(&member);
            self.removals.insert(member, self.length);
        }
        for invite in self.invites.values_mut() {
            if invite.by == *by && log.anchors(held, anchor, &invite.signer).is_err() {
                invite.voided.get_or_insert(self.length);
            }
        }
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Anchored
    #[must_use]
    pub fn voided(&self, held: &dyn Held, by: &Digest, anchor: &Anchor) -> Vec<Digest> {
        let Some(log) = held.account(by).filter(|log| log.root == *by) else {
            return Vec::new();
        };
        self.entered_by(by, &|device| log.anchors(held, anchor, device).is_err())
            .collect()
    }

    /// docs/spec/sync/keys.yaml, Anchored
    fn entered_by<'a>(
        &'a self,
        by: &'a Digest,
        gone: &'a dyn Fn(&[u8; 32]) -> bool,
    ) -> impl Iterator<Item = Digest> + 'a {
        let signed = move |device: &[u8; 32], account: &Digest| account == by && gone(device);
        self.entered
            .iter()
            .filter(move |(member, (device, account))| {
                signed(device, account)
                    || self
                        .admitted_invite(member)
                        .and_then(|invite| self.invites.get(invite))
                        .is_some_and(|invite| signed(&invite.signer, &invite.by))
            })
            .map(|(member, _)| *member)
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Staged
    fn rekey(
        &mut self,
        held: &dyn Held,
        signed: (&[u8; 32], &Anchor, Option<&Digest>),
        key: (&[u8; KEY_ID], &Public, &Digest),
        prev: Option<&Link>,
    ) -> Result<(), SealError> {
        let (id, recipient, members) = key;
        self.linked(prev)?;
        let name = self.fresh(id, recipient)?;
        let fresh = match held.recipients(id) {
            Some(filed) => self.committed(members, filed)?,
            None if self.unfiled.contains(id) => return Err(SealError::unread(*id)),
            None => {
                #[cfg(feature = "counters")]
                {
                    self.rebuilt += self.members.len() as u64;
                }
                let Ok(fresh) = self.committed(members, &[]) else {
                    self.unfiled.insert(*id);
                    return Err(SealError::unread(*id));
                };
                fresh
            }
        };
        for row in &fresh {
            wrapped(held, &row.account, &row.recipient)?;
        }
        self.unfiled.remove(id);
        let audience = Audience::Fresh(&fresh);
        let (by, anchor, account) = signed;
        if let Some(account) = account
            && audience
                .get(account)
                .and_then(|recipient| wrapped_at(held, account, recipient))
                .is_some_and(|(log, at)| log.keyed_at(at) > u64::from(anchor.length))
        {
            return Err(SealError::unadmitted(
                "a key wrapping its signer's account past its anchor",
            ));
        }
        let at = self.generations.len();
        if at == 0 {
            self.first(audience, held, (by, anchor))?;
        }
        let removed = std::mem::take(&mut self.removing);
        for account in &removed {
            self.unwrap_from(at, account);
        }
        for row in fresh.iter().filter(|row| row.named) {
            self.wrap_to(at, row.account, row.recipient);
        }
        self.push(
            Generation {
                id: *id,
                recipient: name,
                at: 0,
                link: prev.cloned(),
            },
            recipient,
        );
        Ok(())
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Staged
    fn committed(&self, members: &Digest, filed: &[Recipient]) -> Result<Vec<Wrapped>, SealError> {
        let before = self
            .generations
            .len()
            .checked_sub(1)
            .map(|newest| Audience::Held(self, newest));
        let mut commitment = Hasher::new(Domain::SEAL_MEMBERS);
        let mut fresh = Vec::new();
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
            let named = named.filter(|row| row.member.kind == Kind::Account);
            let public = match named {
                Some(row) => row.recipient,
                None => *before
                    .and_then(|before| before.get(account))
                    .ok_or_else(|| SealError::forged("a key's members"))?,
            };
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
            fresh.push(Wrapped {
                account: *account,
                recipient: public,
                named: named.is_some(),
            });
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
        Ok(fresh)
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Trusted, Anchored
    fn first(
        &mut self,
        audience: Audience<'_>,
        held: &dyn Held,
        signed: (&[u8; 32], &Anchor),
    ) -> Result<(), SealError> {
        let mut reached = BTreeMap::new();
        let mut admitted = BTreeMap::new();
        for (signer, anchor) in self
            .pending
            .iter()
            .map(|(signer, anchor)| (signer, anchor))
            .chain([signed])
        {
            let account = audience.admitted(held, &self.members, signer, anchor)?;
            anchored(
                held,
                audience,
                reached.get(&account).copied(),
                &account,
                signer,
                anchor,
            )?;
            reached.insert(account, u64::from(anchor.length));
            admitted.insert(*signer, account);
        }
        self.reached = reached;
        // docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Trusted
        for (member, signer, at, via) in &self.joining {
            if let Some(by) = admitted.get(signer) {
                self.admissions.insert(*member, Admission::added(*by, *at));
                if by != member {
                    based(&mut self.bases, *member, *by, via);
                }
            }
        }
        for (signer, account) in admitted {
            self.signed.insert((signer, 0), account);
        }
        self.pending.clear();
        self.joining.clear();
        Ok(())
    }

    /// docs/spec/sync/seal.yaml, Spans
    fn wrap(&self, at: usize, account: &Digest) -> Option<&[u8; 32]> {
        self.wraps
            .range((*account, 0)..=(*account, at))
            .next_back()
            .filter(|(_, span)| at < span.until)
            .map(|(_, span)| &span.recipient)
    }

    /// docs/spec/sync/seal.yaml, Spans
    fn wrap_to(&mut self, at: usize, account: Digest, recipient: [u8; 32]) {
        let covering = self
            .wraps
            .range_mut((account, 0)..=(account, at))
            .next_back()
            .filter(|(_, span)| at < span.until);
        match covering {
            Some((_, span)) if span.recipient == recipient => return,
            Some((&(_, from), span)) if from == at => {
                span.recipient = recipient;
                return;
            }
            Some((_, span)) => span.until = at,
            None => {}
        }
        self.wraps.insert(
            (account, at),
            Span {
                until: usize::MAX,
                recipient,
            },
        );
    }

    /// docs/spec/sync/seal.yaml, Spans
    fn unwrap_from(&mut self, at: usize, account: &Digest) {
        if let Some((_, span)) = self
            .wraps
            .range_mut((*account, 0)..(*account, at))
            .next_back()
            .filter(|(_, span)| at < span.until)
        {
            span.until = at;
        }
    }

    /// docs/spec/sync/seal.yaml, Spans
    fn keyed_at(&self, at: usize) -> u64 {
        self.generations
            .get(at)
            .map_or_default(|generation| generation.at)
    }

    /// docs/spec/sync/seal.yaml, Spans; docs/spec/sync/keys.yaml, Generation, Sender
    fn signs(&self, at: usize, device: &[u8; 32]) -> bool {
        let Some(generation) = self.generations.get(at) else {
            return false;
        };
        let keyed = generation.at.saturating_sub(1);
        let next = self
            .generations
            .get(at + 1)
            .map_or(u64::MAX, |next| next.at.saturating_sub(1));
        self.tenure.get(device).is_some_and(|spans| {
            spans
                .partition_point(|(added, _)| *added < next)
                .checked_sub(1)
                .and_then(|last| spans.get(last))
                .is_some_and(|(_, removed)| *removed > keyed)
        })
    }

    /// docs/spec/sync/seal.yaml, Spans
    fn signer_at(&self, held: &dyn Held, at: usize, signer: &[u8; 32]) -> Option<Digest> {
        if matches!(self.name, Name::Account { .. }) {
            return self.signs(at, signer).then_some(self.root);
        }
        if let Some(account) = self.signed.get(&(*signer, at)) {
            return Some(*account);
        }
        held.holders(signer)
            .into_iter()
            .rev()
            .find(|account| self.wrapped_signs(held, at, account, signer))
    }

    /// docs/spec/sync/seal.yaml, Spans
    fn wrapped_signs(
        &self,
        held: &dyn Held,
        at: usize,
        account: &Digest,
        signer: &[u8; 32],
    ) -> bool {
        self.wrap(at, account)
            .and_then(|recipient| wrapped_at(held, account, recipient))
            .is_some_and(|(log, keyed)| log.signs(keyed, signer))
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/peers.yaml, Seated
    #[must_use]
    pub fn signs_as(&self, held: &dyn Held, account: &Digest, signer: &[u8; 32]) -> bool {
        self.generations.len().checked_sub(1).is_some_and(|at| {
            self.signed.get(&(*signer, at)) == Some(account)
                || self.wrapped_signs(held, at, account, signer)
        })
    }

    /// docs/spec/sync/seal.yaml, Spans; docs/spec/sync/keys.yaml, Sealer
    fn sealer_at(&self, held: &dyn Held, at: usize, signer: &[u8; 32]) -> Option<Digest> {
        held.holders(signer).into_iter().rev().find(|account| {
            self.sealers
                .range((*account, 0)..=(*account, at))
                .next_back()
                .filter(|(_, span)| at < span.until)
                .and_then(|(_, span)| wrapped_at(held, account, &span.recipient))
                .is_some_and(|(log, keyed)| log.signs(keyed, signer))
        })
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Sealer
    #[must_use]
    pub fn sealer(&self, account: &Digest) -> Option<&Digest> {
        if self.members.get(account) != Some(&Kind::Sealer) {
            return None;
        }
        self.admissions.get(account).map(|admission| &admission.by)
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Strict
    fn fresh(&self, id: &[u8; KEY_ID], recipient: &Public) -> Result<[u8; 32], SealError> {
        let name = reaches(recipient)?;
        if self.ids.contains_key(id) || self.publics.contains_key(&name) {
            return Err(SealError::unadmitted("a key an earlier generation named"));
        }
        // docs/spec/fields/sealed.yaml, Ascended
        let newest = self
            .generations
            .last()
            .and_then(|newest| self.published.get(&newest.recipient));
        if newest.is_some_and(|newest| newest.suite > recipient.suite) {
            return Err(SealError::unadmitted(
                "a key of an older suite than the key before it",
            ));
        }
        Ok(name)
    }

    /// docs/spec/sync/seal.yaml, Published
    fn publish(&mut self, member: [u8; 32], name: [u8; 32], public: &Public) {
        self.published.insert(name, public.clone());
        self.recipients.insert(member, name);
    }

    /// docs/spec/sync/seal.yaml, Published
    fn push(&mut self, generation: Generation, public: &Public) {
        if let Some(older) = self.generations.last() {
            self.published.remove(&older.recipient);
        }
        let at = self.generations.len();
        self.ids.insert(generation.id, at);
        self.publics.insert(generation.recipient, at);
        self.published.insert(generation.recipient, public.clone());
        self.generations.push(generation);
    }

    /// docs/spec/sync/seal.yaml, Published
    #[must_use]
    pub fn public(&self, name: &[u8; 32]) -> Option<&Public> {
        self.published.get(name)
    }

    /// docs/spec/sync/seal.yaml, Published
    #[must_use]
    pub fn recipient_of(&self, member: &[u8; 32]) -> Option<&[u8; 32]> {
        self.recipients.get(member)
    }

    fn add(&mut self, member: &Member) -> Result<(), SealError> {
        if !matches!(member.kind, Kind::Account | Kind::Sealer) && !strong(&member.key) {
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
        Ok(())
    }

    fn remove(&mut self, member: &Member) -> Result<(), SealError> {
        if self.members.get(&member.key) != Some(&member.kind) {
            return Err(SealError::unadmitted("a removal of no member"));
        }
        self.members.remove(&member.key);
        if member.kind == Kind::Device {
            close(&mut self.tenure, &member.key, self.length);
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

    fn linked(&self, prev: Option<&Link>) -> Result<(), SealError> {
        if prev.is_some() == self.generations.is_empty() {
            return Err(SealError::malformed("a key's link"));
        }
        Ok(())
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Invited
    #[must_use]
    pub fn invited_by(
        &self,
        invite: &Digest,
        key: &[u8; 32],
        recipient: &[u8; 32],
        inviter: &Fingerprint,
    ) -> bool {
        self.invites.get(invite).is_some_and(|held| {
            held.key == *key && held.recipient == *recipient && inviter.names(&held.by)
        })
    }

    /// docs/spec/sync/seal.yaml, Verifier
    #[must_use]
    pub fn invite(&self, key: &[u8; 32]) -> Option<(&Digest, &[u8; 32])> {
        self.invites
            .iter()
            .find(|(_, held)| held.voided.is_none() && held.key == *key)
            .map(|(digest, held)| (digest, &held.recipient))
    }

    /// docs/spec/sync/seal.yaml, Verifier
    #[must_use]
    pub fn invite_at(&self, invite: &Digest) -> Option<(u64, bool)> {
        self.invites
            .get(invite)
            .map(|held| (held.at, held.voided.is_none()))
    }

    /// docs/spec/sync/keys.yaml, Trusted
    #[must_use]
    pub fn admitted_while(&self, account: &Digest, invite: &Digest) -> bool {
        let (Some(admission), Some(held)) =
            (self.admissions.get(account), self.invites.get(invite))
        else {
            return false;
        };
        held.at < admission.at && held.voided.is_none_or(|voided| admission.at <= voided)
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Trusted
    #[must_use]
    pub fn inviter(&self, invite: &Digest) -> Option<&Digest> {
        self.invites.get(invite).map(|held| &held.by)
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Invited
    pub fn escrows<'a>(
        &'a self,
        held: &'a dyn Held,
    ) -> impl Iterator<Item = (&'a Digest, &'a [u8; 32])> + 'a {
        self.invites
            .iter()
            .filter(|(_, invite)| invite.voided.is_none() && !invite.dropped(held))
            .map(|(digest, invite)| (digest, &invite.recipient))
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Trusted
    #[must_use]
    pub fn basis(&self, account: &Digest) -> Option<&[Digest]> {
        self.bases.get(account).map(Vec::as_slice)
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

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Trusted
    #[must_use]
    pub fn admitted(&self, account: &Digest) -> Option<(&Digest, u64)> {
        self.admissions
            .get(account)
            .map(|admission| (&admission.by, admission.at))
    }

    /// docs/spec/sync/keys.yaml, Anchored
    #[must_use]
    pub fn expelled(&self, device: &[u8; 32]) -> Option<u64> {
        self.expelled.get(device).copied()
    }

    /// docs/spec/sync/keys.yaml, Anchored
    #[must_use]
    pub fn owes(&self, held: &dyn Held, by: &Digest, past: u64) -> bool {
        matches!(self.name, Name::Row { keyed: false, .. })
            && self.member(by)
            && self.cleaned.get(by).is_none_or(|covered| *covered <= past)
            && (self.reached.get(by).is_none_or(|reached| *reached <= past)
                || held.account(by).is_some_and(|log| {
                    self.entered_by(by, &|device| log.left(device, past))
                        .next()
                        .is_some()
                }))
    }

    /// docs/spec/sync/keys.yaml, Anchored
    fn left(&self, device: &[u8; 32], past: u64) -> bool {
        (self.tenure.get(device))
            .and_then(|spans| spans.last())
            .is_some_and(|(_, until)| *until <= past)
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Anchored
    #[must_use]
    pub fn adder(&self, member: &[u8; 32]) -> Option<&[u8; 32]> {
        self.admitted_invite(member).map_or_else(
            || self.entered.get(member).map(|(device, _)| device),
            |invite| self.invites.get(invite).map(|held| &held.signer),
        )
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Anchored
    pub fn removers(&self) -> impl Iterator<Item = (&[u8; 32], &[u8; 32], &Digest)> + '_ {
        self.removers
            .iter()
            .map(|(member, (device, by))| (member, device, by))
    }

    /// docs/spec/sync/seal.yaml, Verifier
    #[must_use]
    pub fn device(&self, key: &[u8; 32]) -> bool {
        self.members.get(key) == Some(&Kind::Device)
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/peers.yaml, Room
    #[must_use]
    pub fn member(&self, key: &[u8; 32]) -> bool {
        matches!(self.members.get(key), Some(Kind::Account | Kind::Sealer))
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Succeeded
    #[must_use]
    pub const fn succeeds(&self) -> Option<&Succession> {
        self.succeeds.as_ref()
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Succeeded
    #[must_use]
    pub fn succession(&self) -> (u32, u32) {
        self.succeeds
            .map_or_default(|succeeds| (succeeds.successions, succeeds.generations))
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Reappended
    #[must_use]
    pub const fn reappended(&self) -> u64 {
        self.reappended
    }

    /// docs/spec/sync/seal.yaml, Verifier
    #[must_use]
    pub fn signs_for(&self, held: &dyn Held, signer: &[u8; 32]) -> Option<Digest> {
        self.signer_at(held, self.generations.len().checked_sub(1)?, signer)
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Generation
    #[must_use]
    pub fn removing(&self) -> bool {
        !self.removing.is_empty()
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Staged
    #[must_use]
    pub fn wrapped(&self, account: &Digest) -> Option<&[u8; 32]> {
        self.wrap(self.generations.len().checked_sub(1)?, account)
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
        self.tips.get(usize::try_from(*from).ok()?)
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
    pub fn removed(&self, member: &Digest) -> Option<u64> {
        self.removals.get(member).copied()
    }

    /// docs/spec/sync/seal.yaml, Verifier
    #[must_use]
    pub fn link(&self, at: u32) -> Option<&Link> {
        self.generations
            .get(usize::try_from(at).ok()?)?
            .link
            .as_ref()
    }

    /// docs/spec/sync/seal.yaml, Verifier
    #[must_use]
    pub fn newest(&self) -> Option<u32> {
        u32::try_from(self.generations.len().checked_sub(1)?).ok()
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Rooted
    pub fn rooted(&self, name: &Name, account: &Digest) -> Result<(), SealError> {
        // docs/spec/sync/keys.yaml, Generation
        if self.generations.is_empty() && !matches!(self.name, Name::Row { keyed: false, .. }) {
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

    /// docs/spec/sync/seal.yaml, Verifier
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

    /// docs/spec/sync/keys.yaml, Trusted
    #[must_use]
    pub fn joined(&self) -> &[Joined] {
        &self.joined
    }

    /// docs/spec/sync/keys.yaml, Trusted
    #[must_use]
    pub fn user(&self) -> Option<&str> {
        match &self.name {
            Name::Account { user } => Some(user),
            Name::Row { .. } => None,
        }
    }

    /// docs/spec/sync/keys.yaml, Labeled, Trusted
    #[must_use]
    pub const fn sealable(&self) -> bool {
        self.keys.keyed()
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Trusted
    #[must_use]
    pub fn admitted_invite(&self, account: &Digest) -> Option<&Digest> {
        self.admissions.get(account)?.invite.as_ref()
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Trusted
    #[must_use]
    pub fn minted(&self, invite: &Digest) -> Option<(&Digest, &[u8; 32])> {
        self.invites
            .get(invite)
            .filter(|held| held.entry == *invite)
            .map(|held| (&held.by, &held.signer))
    }

    /// docs/spec/sync/seal.yaml, Verifier
    #[must_use]
    pub fn ordinal(&self, id: &[u8; KEY_ID]) -> Option<u32> {
        u32::try_from(*self.ids.get(id)?).ok()
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Recipient
    #[must_use]
    pub fn recipient(&self, id: &[u8; KEY_ID], account: &Digest) -> Option<&[u8; 32]> {
        self.wrap(*self.ids.get(id)?, account)
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/fields/sealed.yaml, Envelope
    #[must_use]
    pub fn generation(&self, at: u32) -> Option<(&[u8; KEY_ID], &[u8; 32])> {
        let generation = self.generations.get(usize::try_from(at).ok()?)?;
        Some((&generation.id, &generation.recipient))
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

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Sender
    pub fn sender(
        &self,
        held: &dyn Held,
        generation: (&Key, &Holder),
        id: &[u8; KEY_ID],
        record: &Sender,
    ) -> Result<Key, SealError> {
        let (key, holder) = generation;
        let at = *self
            .ids
            .get(key.id())
            .ok_or_else(|| SealError::unadmitted("a sender record of no generation"))?;
        if self.signer_at(held, at, &record.signer).is_none()
            && self.sealer_at(held, at, &record.signer).is_none()
        {
            return Err(self.open_to(held, at, &record.signer).map_or_else(
                || SealError::forged("a sender record's signer"),
                SealError::behind,
            ));
        }
        verify(
            &record.signer,
            &sender_message(&self.root, key.id(), id, &record.writer, &record.wrap)?,
            &record.signature,
        )?;
        unwrap(holder, &self.root, id, &record.wrap)
    }

    /// docs/spec/sync/seal.yaml, Spans; docs/spec/sync/keys.yaml, Sender
    fn open_to(&self, held: &dyn Held, at: usize, signer: &[u8; 32]) -> Option<Digest> {
        let holders = held.holders(signer);
        let covered = !holders.is_empty();
        let device = |account: &Digest| {
            held.account(account).is_some_and(|log| {
                log.root == *account && log.members.get(signer) == Some(&Kind::Device)
            })
        };
        self.wraps
            .iter()
            .chain(&self.sealers)
            .filter(|((account, from), span)| {
                *from <= at && at < span.until && (!covered || device(account))
            })
            .find(|((account, _), span)| {
                wrapped_at(held, account, &span.recipient)
                    .is_none_or(|(log, keyed)| log.generations.get(keyed + 1).is_none())
            })
            .map(|((account, _), _)| *account)
            .or_else(|| {
                (at + 1 >= self.generations.len()
                    && (!covered
                        || holders.iter().any(|account| {
                            device(account)
                                && !self.members.contains_key(account)
                                && !self.removals.contains_key(account)
                        })))
                .then_some(self.root)
            })
    }
}

/// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Anchored
fn anchored(
    held: &dyn Held,
    audience: Audience<'_>,
    reached: Option<u64>,
    account: &Digest,
    signer: &[u8; 32],
    anchor: &Anchor,
) -> Result<(), SealError> {
    let log = held
        .account(account)
        .filter(|log| log.root == *account)
        .ok_or_else(|| SealError::unadmitted("an audience entry's signer"))?;
    log.anchors(held, anchor, signer)?;
    let length = u64::from(anchor.length);
    let keyed = audience
        .get(account)
        .and_then(|recipient| wrapped_at(held, account, recipient))
        .map_or_default(|(log, at)| log.keyed_at(at));
    if length < keyed || reached.is_some_and(|reached| length < reached) {
        return Err(SealError::unadmitted(
            "an anchor behind its account's place in the log",
        ));
    }
    Ok(())
}

/// docs/spec/sync/keys.yaml, Reappended
#[must_use]
pub fn carries(was: &Op, op: &Op) -> bool {
    match (was, op) {
        (Op::Add { member: was, .. }, Op::Add { member, .. })
        | (Op::Remove { member: was }, Op::Remove { member }) => was == member,
        (Op::Invited { member: was, .. }, Op::Add { member, .. }) => {
            member.kind == Kind::Account && member.key == *was
        }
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

fn based(bases: &mut BTreeMap<Digest, Vec<Digest>>, member: Digest, by: Digest, via: &[Digest]) {
    let mut pinned: Vec<Digest> = via
        .iter()
        .filter(|each| **each != member)
        .copied()
        .collect();
    pinned.push(by);
    bases.insert(member, pinned);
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

const fn order(recipient: &Recipient) -> ([u8; 32], u8) {
    (recipient.member.key, recipient.member.kind as u8)
}

fn commit(hash: &mut Hasher, recipient: &Recipient) {
    hash.fixed(&[recipient.member.kind as u8])
        .fixed(&recipient.member.key)
        .fixed(&recipient.recipient);
}

/// docs/spec/sync/seal.yaml, Entries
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

/// docs/spec/sync/seal.yaml, Entries; docs/spec/sync/keys.yaml, Rooted
/// docs/spec/sync/seal.yaml, Published; docs/spec/sync/keys.yaml, Strict;
/// docs/spec/fields/sealed.yaml, Suited
fn reaches(recipient: &Public) -> Result<[u8; 32], SealError> {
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

fn sender_message(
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
        from: Option<Anchor>,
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
