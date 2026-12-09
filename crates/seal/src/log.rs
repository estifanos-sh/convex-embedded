use std::collections::{BTreeMap, BTreeSet};

use value::{Digest, Domain, Hasher, Limits, Writer};

use crate::invite::proves;
use crate::key::{KEY_ID, authored, strong, verify};
use crate::layout::{Anchor, Body, Entry, Kind, Link, Member, Name, Op, Sender, Wrap};
use crate::text::Fingerprint;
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
    /// The op and digest of the entry a re-append's `from` names, where this verifier holds the
    /// log the successor succeeds verified that far; none where it does not
    /// (docs/spec/sync/keys.yaml, Reappended).
    fn reappends(&self, _from: &Anchor) -> Option<(&Op, &Digest)> {
        None
    }
    /// Whether the log a successor succeeds holds, at a length past `after` and short of
    /// `before`, as far as this verifier verified it, a `Remove` of a member `names` names
    /// (docs/spec/sync/keys.yaml, Reappended).
    fn skips(&self, _after: u64, _before: u64, _names: &dyn Fn(&Member) -> bool) -> bool {
        false
    }
}

/// A log's generation as its holder verified it: the key's id and public half, and the link to
/// the one before it (docs/spec/sync/keys.yaml, Generation). Who signs under it is not copied into
/// it: an account's devices are its tenure (`Log::signs`), an audience's accounts its wrap spans and
/// its entries' signers (`Log::wraps`, `Log::signed`), so a verifier holds N + the changes, never a
/// member list a generation.
struct Generation {
    id: [u8; KEY_ID],
    recipient: [u8; 32],
    /// An account's: the length of its log once its `Key` joined it.
    at: u64,
    /// The previous generation's secret sealed under this one, past the first.
    link: Option<Link>,
}

/// A run of an audience's generations one member account is wrapped at under one recipient: from
/// the generation keying the span to `until`, the first generation past it, open while no `Key`
/// has left the account out or wrapped it afresh. A `Remove` leaves the span open until the next
/// `Key`, so a record under the generation it was removed in keeps opening
/// (docs/spec/sync/keys.yaml, Sender).
struct Span {
    until: usize,
    recipient: [u8; 32],
}

/// The accounts one audience generation is wrapped to: a held generation's, read from the log's
/// spans, or a fresh `Key`'s, in member order, checked before it joins the log so a refused entry
/// leaves the log as it was (docs/spec/sync/keys.yaml, Split).
#[derive(Clone, Copy)]
enum Audience<'a> {
    Held(&'a Log, usize),
    Fresh(&'a [Wrapped]),
}

/// A fresh `Key`'s wrap of one member account: its public half, and whether its filed recipients
/// name it afresh (docs/spec/sync/keys.yaml, Staged).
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

    /// The account `signer` signed an entry of this generation for.
    fn signed(self, signer: &[u8; 32]) -> Option<&'a Digest> {
        match self {
            Self::Held(log, at) => log.signed.get(&(*signer, at)),
            Self::Fresh(_) => None,
        }
    }

    /// The first account, in key order, wrapped here whose log is held shorter than `length` and
    /// not yet read as far as the deployment answered.
    fn behind(self, held: &dyn Held, length: u64) -> Option<Digest> {
        let short = |account: &Digest| {
            !held.read(account) && held.account(account).is_some_and(|log| log.length < length)
        };
        match self {
            Self::Held(log, at) => log
                .wraps
                .iter()
                .filter(|((_, from), span)| *from <= at && at < span.until)
                .map(|((account, _), _)| account)
                .find(|account| short(account))
                .copied(),
            Self::Fresh(rows) => rows
                .iter()
                .map(|row| &row.account)
                .find(|account| short(account))
                .copied(),
        }
    }

    /// The member account an audience entry's signer signs for: the account whose log holds its
    /// anchor's tip, never one a device key copied into another account resolves to, while that
    /// account is a member and the signer a device of the generation it is wrapped at. While no
    /// held log holds the tip and an account it is wrapped to is held shorter than the anchor and
    /// not yet read as far as the deployment answered, that account's log is waited for
    /// (docs/spec/sync/keys.yaml, Anchored).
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

/// The generation of `account`'s held log whose public half is `recipient`, waited for while that
/// log is not yet read as far as the deployment answered, and refused once it is
/// (docs/spec/sync/keys.yaml, Recipient, Anchored).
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

/// The generation of `account`'s held log whose public half is `recipient`: the log and its place.
fn wrapped_at<'h>(
    held: &'h dyn Held,
    account: &Digest,
    recipient: &[u8; 32],
) -> Option<(&'h Log, usize)> {
    let log = held.account(account).filter(|log| &log.root == account)?;
    log.publics.get(recipient).map(|at| (log, *at))
}

/// An audience's `Invite` as its log holds it: its keys' public halves, its place, the member
/// account and device that signed it, and whether it is live: no `Invited` names it, no `Remove`
/// follows it and its signer's account still holds the device (docs/spec/sync/keys.yaml, Invited).
struct Invite {
    key: [u8; 32],
    recipient: [u8; 32],
    at: u64,
    by: Digest,
    signer: [u8; 32],
    live: bool,
}

impl Invite {
    /// docs/spec/sync/keys.yaml, Invited: whether its signer's account log at `inviter`, the
    /// anchor an `Invited` names in it, no longer holds the device that signed it: read at that
    /// prefix, never at the verifier's tip, so a stale verifier and a fresh one agree; a log not
    /// yet read as far is waited for, and an anchor it does not hold is forged.
    fn unheld(&self, held: &dyn Held, inviter: &Anchor) -> Result<bool, SealError> {
        let log = held
            .account(&self.by)
            .filter(|log| log.root == self.by)
            .ok_or_else(|| SealError::behind(self.by))?;
        match log.anchors(inviter, &self.signer) {
            Ok(()) => Ok(false),
            Err(SealError::Unadmitted(_)) => Ok(true),
            Err(SealError::Behind(_)) if held.read(&self.by) => {
                Err(SealError::forged("an invited entry's inviter anchor"))
            }
            Err(error) => Err(error),
        }
    }

    /// Whether its signer's account log, as `held` holds it now, no longer holds the device that
    /// signed it: an invite the device escrowing a generation wraps nothing to
    /// (docs/spec/sync/keys.yaml, Anchored).
    fn dropped(&self, held: &dyn Held) -> bool {
        held.account(&self.by)
            .is_some_and(|log| log.root == self.by && !log.device(&self.signer))
    }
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
    /// An audience's: each member account's spans of generations, by the account and the first
    /// generation of each (docs/spec/sync/keys.yaml, Generation, Recipient).
    wraps: BTreeMap<(Digest, usize), Span>,
    /// An audience's: the account each device signed its entries of a generation for, by the device
    /// and the generation (docs/spec/sync/keys.yaml, Generation).
    signed: BTreeMap<([u8; 32], usize), Digest>,
    /// Each entry's digest by its place; an account's also each device's spans of membership, the
    /// place of the entry adding it and of the one removing it (docs/spec/sync/keys.yaml, Anchored).
    tips: Vec<Digest>,
    tenure: BTreeMap<[u8; 32], Vec<(u64, u64)>>,
    /// An account's keys: unkeyed, keyed with its current link, or reset with no `Key` since.
    keys: Keys,
    pins: BTreeSet<Digest>,
    /// An audience's signers before its first `Key`, each with its entry's anchor, admitted under
    /// that key's generation.
    pending: Vec<([u8; 32], Anchor)>,
    /// An audience's: the length of each member account's log its entries' anchors have reached
    /// (docs/spec/sync/keys.yaml, Anchored).
    reached: BTreeMap<Digest, u64>,
    /// An audience's members joined before its first `Key`: each with its joining entry's signer,
    /// place and `via`, admitted once that key names the signer's account.
    joining: Vec<(Digest, [u8; 32], u64, Vec<Digest>)>,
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
    /// An audience's sealers: each sealer account's spans of generations it seals under, by the
    /// account and the first generation of each, at the account generation its `Add` names
    /// (docs/spec/sync/keys.yaml, Sealer).
    sealers: BTreeMap<(Digest, usize), Span>,
    /// The members an audience removed past its newest `Key` and not added since, whom no
    /// generation is re-keyed past yet (docs/spec/sync/keys.yaml, Generation).
    removing: BTreeSet<Digest>,
    /// The log an audience succeeds, as its `Succeeds` states it (docs/spec/sync/keys.yaml,
    /// Succeeded).
    succeeds: Option<Succession>,
    /// A successor's: the length of the succeeded log through the newest entry re-appended here,
    /// each re-append past the one before it, so one entry is re-appended once
    /// (docs/spec/sync/keys.yaml, Reappended).
    reappended: u64,
    /// Each device's label of itself.
    labels: BTreeMap<[u8; 32], Labeled>,
    /// An account's: each current device an `Approved` added, by the proof it carries, which only
    /// that device checks (docs/spec/sync/keys.yaml, Approved).
    approvals: BTreeMap<[u8; 32], [u8; 32]>,
    /// An audience's invites, by their entries' digests (docs/spec/sync/keys.yaml, Invited).
    invites: BTreeMap<Digest, Invite>,
    /// An audience's: each member account's basis, the accounts whose entries gave the device
    /// that added it the pin it added under, the signer's own account among them
    /// (docs/spec/sync/keys.yaml, Trusted, Added).
    bases: BTreeMap<Digest, Vec<Digest>>,
    /// A keyless audience's: the account generation each member's `Add` or `Invited` names
    /// (docs/spec/sync/keys.yaml, Generation).
    named: BTreeMap<Digest, [u8; 32]>,
    /// An audience's: the device that signed each member's admitting entry and the account it
    /// signed for, which a keyless re-anchor voids once that account removed the device
    /// (docs/spec/sync/keys.yaml, Anchored).
    entered: BTreeMap<Digest, ([u8; 32], Digest)>,
}

/// docs/spec/sync/keys.yaml, Linked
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

/// An account's `Linked` entry, at the generation newest at its place.
pub struct Coded {
    pub generation: u32,
    pub key: [u8; 32],
    pub nonce: [u8; 12],
    pub sealed: [u8; 32],
}

/// An audience's `Succeeds` entry: the log it succeeds, at the length and tip its creator verified
/// it to, the successions the row passed through to this root, and the generations the roots
/// before it held, the ordinal of this log's first; a device that first meets the row at this root
/// reads its era and ordinals from them (docs/spec/sync/keys.yaml, Succeeded).
#[derive(Clone, Copy)]
pub struct Succession {
    pub root: Digest,
    pub length: u32,
    pub tip: Digest,
    pub successions: u32,
    pub generations: u32,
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
                joining.push((member.key, first.body.signer, 0, Vec::new()));
            }
            _ => return Err(SealError::unadmitted("a root its signer may not make")),
        }
        if !strong(&first.body.signer) {
            return Err(SealError::unadmitted("a weak signer"));
        }
        let root = first.digest()?;
        let tips = vec![root];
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
            wraps: BTreeMap::new(),
            signed: BTreeMap::new(),
            tips,
            tenure,
            keys: Keys::Unkeyed,
            pins: BTreeSet::new(),
            pending,
            reached: BTreeMap::new(),
            joining,
            admissions: BTreeMap::new(),
            adders: BTreeMap::new(),
            removers: BTreeMap::new(),
            removals: BTreeMap::new(),
            sealers: BTreeMap::new(),
            removing: BTreeSet::new(),
            succeeds: None,
            reappended: 0,
            labels: BTreeMap::new(),
            approvals: BTreeMap::new(),
            invites: BTreeMap::new(),
            bases: BTreeMap::new(),
            named: BTreeMap::new(),
            entered: BTreeMap::new(),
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
                if entry.body.anchor.is_some() || entry.body.from.is_some() {
                    return Err(SealError::malformed("an account entry's anchor"));
                }
                self.own(entry)?;
                self.tips.push(tip);
            }
            Name::Audience { .. } => {
                self.audience(entry, &tip, held)?;
                self.tips.push(tip);
            }
        }
        self.tip = tip;
        self.length += 1;
        Ok(())
    }

    /// An account's entry: signed by a current device, its link member's one `Add` of a device,
    /// or its recovery member's `Reset` and own removal; a link member is added only by a device's
    /// `Linked` and a recovery member by its `Add`, each only while the log holds none, a device
    /// approved by a device's `Approved` only past the first `Key` and no `Reset` its `Key` has not
    /// followed, and each device labels itself once (docs/spec/sync/keys.yaml, Keyring, Linked,
    /// Labeled, Approved).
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
                },
                Kind::Device,
            ) if via.is_empty()
                && (member.kind == Kind::Device
                    || (member.kind == Kind::Recovery && !self.holds(Kind::Recovery))) =>
            {
                self.add(member)?;
            }
            (Op::Linked { key, nonce, sealed }, Kind::Device)
                if !self.holds(Kind::Link) && self.keys.keyed() =>
            {
                self.add(&Member {
                    kind: Kind::Link,
                    key: *key,
                })?;
                self.keys = Keys::Keyed(Some(Coded {
                    generation: self.newest().unwrap_or_default(),
                    key: *key,
                    nonce: *nonce,
                    sealed: *sealed,
                }));
            }
            (Op::Approved { member, proof }, Kind::Device) if self.keys.keyed() => {
                self.add(&Member {
                    kind: Kind::Device,
                    key: *member,
                })?;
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
                },
                Kind::Link,
            ) if via.is_empty() && member.kind == Kind::Device && !self.spent.contains(&signer) => {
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
        self.approvals.retain(|device, _| device == keep);
        self.keys = Keys::Reset;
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
        for (key, kind) in &self.members {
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
        if !self.keys.keyed() {
            self.keys = Keys::Keyed(None);
        }
        self.push(Generation {
            id: *id,
            recipient: *recipient,
            at: self.length + 1,
            link: prev.cloned(),
        });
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
        let Some(newest) = self.generations.len().checked_sub(1) else {
            return Ok(None);
        };
        let audience = Audience::Held(self, newest);
        let account = audience.admitted(held, &self.members, signer, anchor)?;
        let reached = self.reached.get(&account).copied();
        anchored(held, audience, reached, &account, signer, anchor)?;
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

    /// The entries' digests, in log order: what each audience entry's anchor names of an account's
    /// log, and the chain digest a room frame's anchor states of an audience's.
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
        // docs/spec/sync/keys.yaml, Invited: an `Invited` is signed by a device of the account it
        // adds, no member yet, so its signer is read from that account's own log.
        let account = match &entry.body.op {
            Op::Invited { .. } => None,
            _ => self.signer(held, &signer, anchor)?,
        };
        // docs/spec/sync/keys.yaml, Generation: an audience that holds no `Key` reads each entry's
        // signer at its anchor alone, the account generation its member's `Add` names.
        let keyless = newest.is_none()
            && matches!(
                &entry.body.op,
                Op::Add {
                    recipient: Some(_),
                    ..
                } | Op::Invite { .. }
                    | Op::Anchor
            );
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
                        self.admissions.insert(member.key, (by, self.length));
                        if !keyless {
                            self.adders.insert(member.key, signer);
                        }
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
            // docs/spec/sync/keys.yaml, Invited: a member's device mints an invite, live until an
            // `Invited` names it or a `Remove` follows it.
            Op::Invite { key, recipient } => {
                let by = account.ok_or_else(|| SealError::unadmitted("an invite of no member"))?;
                if !strong(key) || !wrappable(recipient) {
                    return Err(SealError::unadmitted("an invite's keys"));
                }
                // docs/spec/sync/keys.yaml, Reappended: a re-appended invite keeps the digest its
                // text names.
                self.invites.insert(
                    entry.body.from.as_ref().map_or(*tip, |from| from.tip),
                    Invite {
                        key: *key,
                        recipient: *recipient,
                        at: self.length,
                        by,
                        signer,
                        live: true,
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
            // docs/spec/sync/keys.yaml, Anchored: a keyless audience's re-anchor past a removal
            // voids every entry the removed device signed; past the first `Key` a re-key does it.
            Op::Anchor => {
                if let (true, Some(by)) = (keyless, account) {
                    self.reanchor(held, &by, anchor);
                }
            }
            // docs/spec/sync/keys.yaml, Sealer: a sealer is added past the first `Key`, at the
            // account generation its `Add` names, by a device of a member account, and wrapped
            // nothing.
            Op::Add {
                member,
                recipient: Some(recipient),
                ..
            } if member.kind == Kind::Sealer => {
                let (Some(newest), Some(by)) = (newest, account) else {
                    return Err(SealError::unadmitted("a sealer before the first key"));
                };
                wrapped(held, &member.key, recipient)?;
                self.add(member)?;
                self.admissions.insert(member.key, (by, self.length));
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
                self.adders.remove(&member.key);
                self.named.remove(&member.key);
                self.entered.remove(&member.key);
                // docs/spec/sync/keys.yaml, Invited: a `Remove` voids every invite before it.
                for invite in self.invites.values_mut() {
                    invite.live = false;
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
            // docs/spec/sync/keys.yaml, Succeeded: only an audience's second entry, signed by its
            // root's signer.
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
            // docs/spec/sync/keys.yaml, Keyring: no device writes `Named`, so none is admitted.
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

    /// docs/spec/sync/keys.yaml, Reappended: the length of the succeeded log through the entry
    /// `entry` re-appends, none for an entry that re-appends nothing: only a successor's `Add`,
    /// `Remove`, `Key` or `Invite`, of an entry past the prefix its `Succeeds` states and past the
    /// one re-appended before it, which, where `held` holds that log so far, is the entry its
    /// `from` names and carries over (`carries`), and passes over no `Remove` there of a member
    /// this log names.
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

    /// The member account a keyless audience's entry is signed for: the account whose log holds
    /// its anchor's tip, a member, its signer a device of it at that anchor, never behind an
    /// anchor of that account the log already reached (docs/spec/sync/keys.yaml, Generation,
    /// Anchored).
    fn keyless(
        &self,
        held: &dyn Held,
        signer: &[u8; 32],
        anchor: &Anchor,
    ) -> Result<Digest, SealError> {
        let log = held
            .anchored(&anchor.tip)
            .ok_or_else(|| SealError::unadmitted("an anchor no member's log holds"))?;
        let account = log.root;
        if self.members.get(&account) != Some(&Kind::Account) {
            return Err(SealError::unadmitted("an audience entry's signer"));
        }
        log.anchors(anchor, signer)?;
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

    /// docs/spec/sync/keys.yaml, Invited: the joining account's own add under a live invite,
    /// signed by a device of that account at its anchor, its proof the invite key's over the
    /// `Invite` entry's digest and the account, wrapped in a keyed audience to the newest
    /// generation at the account generation it names.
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
                SealError::unadmitted("an invited entry anchored outside its account")
            })?;
        log.anchors(anchor, signer)?;
        let held_invite = self
            .invites
            .get(invite)
            .filter(|held| held.live)
            .ok_or_else(|| SealError::unadmitted("a join of no live invite"))?;
        if !proves(&held_invite.key, proof, invite, member) {
            return Err(SealError::forged("a join's proof"));
        }
        let by = held_invite.by;
        // docs/spec/sync/keys.yaml, Invited: the inviter's log is read at the anchor the entry
        // names, no earlier than this log's own entries have reached it, so no joiner backdates
        // past a removal the audience has already seen.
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
            held.live = false;
        }
        self.removers.remove(member);
        self.removing.remove(member);
        self.admissions.insert(*member, (by, self.length));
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

    /// docs/spec/sync/keys.yaml, Anchored: a keyless audience's `Anchor{}` by a device of `by` at
    /// `anchor` voids every member an entry of a device `by`'s log no longer held there admitted,
    /// and every invite such a device signed, for no place the deployment orders tells a backdated
    /// entry from an honest one; the same append adds again whom it keeps.
    fn reanchor(&mut self, held: &dyn Held, by: &Digest, anchor: &Anchor) {
        let Some(log) = held.account(by).filter(|log| log.root == *by) else {
            return;
        };
        let gone = |device: &[u8; 32]| log.anchors(anchor, device).is_err();
        let voided: Vec<Digest> = self
            .entered
            .iter()
            .filter(|(_, (device, account))| account == by && gone(device))
            .map(|(member, _)| *member)
            .collect();
        for member in voided {
            self.members.remove(&member);
            self.entered.remove(&member);
            self.named.remove(&member);
            self.bases.remove(&member);
            self.admissions.remove(&member);
            self.removals.insert(member, self.length);
        }
        for invite in self.invites.values_mut() {
            if invite.by == *by && gone(&invite.signer) {
                invite.live = false;
            }
        }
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
            wrapped(held, account, &public)?;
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
        self.push(Generation {
            id: *id,
            recipient: *recipient,
            at: 0,
            link: prev.cloned(),
        });
        Ok(())
    }

    /// The first `Key`, signed by `signer` at `anchor`, admits every entry before it: each
    /// signer's account at its anchor, and so who admitted each member before it
    /// (docs/spec/sync/keys.yaml, Trusted, Anchored).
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
        // docs/spec/sync/keys.yaml, Trusted: an `Add` before the first `Key` gives the basis any
        // `Add` does, its `via` and its signer's account, once that key names the signer's account.
        for (member, signer, at, via) in &self.joining {
            if let Some(by) = admitted.get(signer) {
                self.admissions.insert(*member, (*by, *at));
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

    /// The recipient `account` is wrapped at under the audience generation `at`.
    fn wrap(&self, at: usize, account: &Digest) -> Option<&[u8; 32]> {
        self.wraps
            .range((*account, 0)..=(*account, at))
            .next_back()
            .filter(|(_, span)| at < span.until)
            .map(|(_, span)| &span.recipient)
    }

    /// Wraps `account` at `recipient` from the generation `at`, the newest or the one a `Key`
    /// joins: a span covering `at` is open, as a `Key` closes every span it leaves.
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

    /// Ends `account`'s span before the generation `at`, which does not wrap it.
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

    /// The length of an account's log once the `Key` of its generation `at` joined it.
    fn keyed_at(&self, at: usize) -> u64 {
        self.generations
            .get(at)
            .map_or_default(|generation| generation.at)
    }

    /// Whether `device` signs under this account's generation `at`: a device of the account at its
    /// `Key`, or one it added before the next, a later removal leaving it, read from its spans of
    /// membership (docs/spec/sync/keys.yaml, Generation, Sender).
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

    /// The member account the device `signer` signs for under the generation `at`: an account's
    /// own root while it is a device of it there; an audience's, the account it signed an entry of
    /// that generation for, or else an account it wraps there whose generation it is wrapped at
    /// holds the device, read from each account's own log as held now, so a device the account
    /// adds or keeps after this `Key` is found by a log kept since as by one verified afresh.
    fn signer_at(&self, held: &dyn Held, at: usize, signer: &[u8; 32]) -> Option<Digest> {
        if matches!(self.name, Name::Account { .. }) {
            return self.signs(at, signer).then_some(self.root);
        }
        if let Some(account) = self.signed.get(&(*signer, at)) {
            return Some(*account);
        }
        held.holders(signer).into_iter().rev().find(|account| {
            self.wrap(at, account)
                .and_then(|recipient| wrapped_at(held, account, recipient))
                .is_some_and(|(log, keyed)| log.signs(keyed, signer))
        })
    }

    /// The sealer account the device `signer` seals for under the generation `at`: one whose span
    /// covers `at`, `signer` a device of the account generation its `Add` names
    /// (docs/spec/sync/keys.yaml, Sealer).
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

    /// The member account whose device added `account` as this audience's sealer, while it is one
    /// (docs/spec/sync/keys.yaml, Sealer).
    #[must_use]
    pub fn sealer(&self, account: &Digest) -> Option<&Digest> {
        if self.members.get(account) != Some(&Kind::Sealer) {
            return None;
        }
        self.admissions.get(account).map(|(by, _)| by)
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

    /// The account's current link: its member and its sealed code, and the generation it is
    /// sealed under (docs/spec/sync/keys.yaml, Linked).
    #[must_use]
    pub const fn coded(&self) -> Option<&Coded> {
        match &self.keys {
            Keys::Keyed(coded) => coded.as_ref(),
            Keys::Unkeyed | Keys::Reset => None,
        }
    }

    /// Whether a `Reset` is the log's last change of its members no `Key` has followed, before
    /// which it takes no `Linked` (docs/spec/sync/keys.yaml, Linked).
    #[must_use]
    pub const fn unkeyed(&self) -> bool {
        matches!(self.keys, Keys::Reset)
    }

    /// Whether the link member `key` has added its one device (docs/spec/sync/keys.yaml, Linked).
    #[must_use]
    pub fn spent(&self, key: &[u8; 32]) -> bool {
        self.spent.contains(key)
    }

    /// The proof of the `Approved` that added the current device `device`, none for a device added
    /// otherwise (docs/spec/sync/keys.yaml, Approved).
    #[must_use]
    pub fn approval(&self, device: &[u8; 32]) -> Option<&[u8; 32]> {
        self.approvals.get(device)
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

    /// docs/spec/sync/keys.yaml, Invited: whether this log holds, as the entry whose digest is
    /// `invite`, an `Invite` of `key` signed by a device of an account `inviter` names, the
    /// account the invite's text pinned: what a joiner admits a log by, so a log the deployment
    /// roots for the row, or a copied `Invite`, is refused.
    #[must_use]
    pub fn invited_by(&self, invite: &Digest, key: &[u8; 32], inviter: &Fingerprint) -> bool {
        self.invites
            .get(invite)
            .is_some_and(|held| held.key == *key && inviter.names(&held.by))
    }

    /// The live invite whose key is `key`: its entry's digest and its escrow's recipient.
    #[must_use]
    pub fn invite(&self, key: &[u8; 32]) -> Option<(&Digest, &[u8; 32])> {
        self.invites
            .iter()
            .find(|(_, held)| held.live && held.key == *key)
            .map(|(digest, held)| (digest, &held.recipient))
    }

    /// The place of the invite entry `invite`, and whether it is live.
    #[must_use]
    pub fn invite_at(&self, invite: &Digest) -> Option<(u64, bool)> {
        self.invites.get(invite).map(|held| (held.at, held.live))
    }

    /// The member account whose device signed the invite entry `invite`: the root a joiner's link
    /// pin names (docs/spec/sync/keys.yaml, Trusted).
    #[must_use]
    pub fn inviter(&self, invite: &Digest) -> Option<&Digest> {
        self.invites.get(invite).map(|held| &held.by)
    }

    /// Each live invite, by its entry's digest, with its escrow's recipient: what every `Key` of
    /// the audience wraps its generation to (docs/spec/sync/keys.yaml, Invited), none whose signer
    /// `held` no longer holds a device, which that `Key` voids (Anchored).
    pub fn escrows<'a>(
        &'a self,
        held: &'a dyn Held,
    ) -> impl Iterator<Item = (&'a Digest, &'a [u8; 32])> + 'a {
        self.invites
            .iter()
            .filter(|(_, invite)| invite.live && !invite.dropped(held))
            .map(|(digest, invite)| (digest, &invite.recipient))
    }

    /// docs/spec/sync/keys.yaml, Trusted: the basis a via pin of `account` taken from this
    /// audience has, the accounts whose entries gave the device that added it its pin, that
    /// device's own account among them.
    #[must_use]
    pub fn basis(&self, account: &Digest) -> Option<&[Digest]> {
        self.bases.get(account).map(Vec::as_slice)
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

    /// The log this audience succeeds, as its `Succeeds` states it (docs/spec/sync/keys.yaml,
    /// Succeeded).
    #[must_use]
    pub const fn succeeds(&self) -> Option<&Succession> {
        self.succeeds.as_ref()
    }

    /// docs/spec/sync/keys.yaml, Succeeded: the successions the row passed through to this log's
    /// root, and the ordinal among the row's generations of this log's first, as its `Succeeds`
    /// states them; both 0 for a row's first root.
    #[must_use]
    pub fn succession(&self) -> (u32, u32) {
        self.succeeds
            .map_or_default(|succeeds| (succeeds.successions, succeeds.generations))
    }

    /// docs/spec/sync/keys.yaml, Reappended: the length of the succeeded log through the newest
    /// entry this successor re-appended, 0 for none.
    #[must_use]
    pub const fn reappended(&self) -> u64 {
        self.reappended
    }

    /// The member account the device `signer` signs for under the newest generation.
    #[must_use]
    pub fn signs_for(&self, held: &dyn Held, signer: &[u8; 32]) -> Option<Digest> {
        self.signer_at(held, self.generations.len().checked_sub(1)?, signer)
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
        self.wrap(self.generations.len().checked_sub(1)?, account)
    }

    /// Every device this account's log ever held.
    pub fn devices(&self) -> impl Iterator<Item = &[u8; 32]> + '_ {
        self.tenure.keys()
    }

    /// The place of the entry that made `device` this account's device in its current tenure,
    /// none once removed: its room author's device place (docs/spec/sync/peers.yaml, Room).
    #[must_use]
    pub fn seated(&self, device: &[u8; 32]) -> Option<u64> {
        self.tenure
            .get(device)?
            .last()
            .filter(|span| span.1 == u64::MAX)
            .map(|span| span.0)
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
        self.wrap(*self.ids.get(id)?, account)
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
    /// A signer the held logs do not admit, `Behind` the log whose later entry could still admit
    /// it; one no log can admit; an admitted signer's failing signature; or a wrap that does not
    /// open.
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

    /// docs/spec/sync/keys.yaml, Sender: a log whose later entry could still admit a signer under
    /// the generation `at`: the first account it wraps at `at`, or sealer whose span covers it,
    /// whose held log names no generation past the one wrapped, since a device that account adds
    /// before its next `Key` signs under it; else this audience's own while `at` is its newest,
    /// since a later `Add` names a member at it. None once every such log closed `at`.
    ///
    /// A signer a held account log holds is covered: only an account whose log holds it as a
    /// device now could still admit it, and this audience's own only for such an account it holds
    /// as no member and never removed, so a device its account removed, or one of a member removed
    /// before `at` was keyed, is refused, never waited on.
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

/// docs/spec/sync/keys.yaml, Anchored: an audience entry `signer` signed for `account` names a
/// prefix of that account's log in which it is a device, never shorter than the place of the
/// account generation `audience` wraps it at, nor than the length an earlier entry's anchor of
/// that account `reached`.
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
    log.anchors(anchor, signer)?;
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

/// Ends `device`'s current span of membership at `place`.
/// Files `member`'s basis: the pin's `via` accounts without `member`, then the signer's account `by`.
/// docs/spec/sync/keys.yaml, Reappended: whether `op` carries over the succeeded log's `was`: an
/// `Add` of the member an `Add` or `Invited` named, a `Remove` of the member a `Remove` named, a
/// `Key` for a `Key`, the same `Invite`; the rule the deployment's append applies alike.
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

/// The commitment a `Key` entry's `members` holds: its recipients, in member order.
///
/// # Errors
/// Audience not in strictly ascending member order.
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
/// identifier, an id past its longest id. An account's name is its principal, a user id or a token
/// identifier, which Convex does not bound: only the signed entry naming it does
/// (docs/spec/sync/keys.yaml, Rooted).
fn bounded(op: &Op) -> Result<(), SealError> {
    let fits = match op {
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
        Self::reappended(device, prev, anchor, op, None)
    }

    /// [`Self::signed`], re-appending the entry of a succeeded log `from` names, its length there
    /// and its digest (docs/spec/sync/keys.yaml, Reappended).
    ///
    /// # Errors
    /// A name past Convex's bounds, `limitExceeded`.
    pub fn reappended(
        device: &Device,
        prev: Digest,
        anchor: Option<Anchor>,
        op: Op,
        from: Option<Anchor>,
    ) -> Result<Self, SealError> {
        bounded(&op)?;
        let body = Body {
            prev,
            signer: device.key(),
            anchor,
            op,
            from,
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
