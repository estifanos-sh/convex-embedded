//! docs/spec/sync/keys.yaml, Anchored

use std::collections::{BTreeMap, BTreeSet};

use value::{Digest, Limits};

use crate::invite::proves;
use crate::key::{KEY_ID, strong, verify};
use crate::layout::{Anchor, Entry, Kind, Link, Member, Name, Op, Public, Seen, Sender};
use crate::log::{Chain, Held, History, Logs, reaches, sender_message};
use crate::staging::Claim;
#[cfg(feature = "component")]
use crate::suite::Suite;
use crate::suite::named;
use crate::text::Fingerprint;
use crate::{Holder, Key, SealError, unwrap};

/// docs/spec/sync/keys.yaml, Anchored
#[derive(Debug)]
pub enum Refusal {
    Behind { log: Digest, length: u32 },
    Unsettled { log: Digest, node: u32 },
    Unsuited(u32),
    Refused(SealError),
}

impl From<SealError> for Refusal {
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn from(error: SealError) -> Self {
        match error {
            SealError::Unsuited(suite) => Self::Unsuited(suite),
            error => Self::Refused(error),
        }
    }
}

impl From<Refusal> for SealError {
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn from(refusal: Refusal) -> Self {
        match refusal {
            Refusal::Behind { log, .. } | Refusal::Unsettled { log, .. } => Self::behind(log),
            Refusal::Unsuited(suite) => Self::unsuited(suite),
            Refusal::Refused(error) => error,
        }
    }
}

/// docs/spec/sync/keys.yaml, Anchored
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Now {
    Member,
    Dropped,
    Gone,
}

/// docs/spec/sync/keys.yaml, Paged
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Row {
    Member(Digest),
    Node(u32),
    Signed(Digest, [u8; 32], u32),
    SignedBy(Digest),
    Invite(Digest),
    Id([u8; KEY_ID]),
    Name([u8; 32]),
}

/// docs/spec/sync/keys.yaml, Anchored
#[derive(Clone, Copy, PartialEq, Eq)]
struct Signer {
    account: Digest,
    device: [u8; 32],
}

/// docs/spec/sync/keys.yaml, Anchored
const ROOT: u32 = 0;

/// docs/spec/sync/keys.yaml, Paged
const CALL: usize = 16;
/// docs/spec/sync/keys.yaml, Paged; docs/spec/sync/auth/partitions.yaml, Principal
const SESSION: usize = 9;
/// docs/spec/sync/keys.yaml, Paged
const ADD: usize = 4;

/// docs/spec/sync/keys.yaml, Paged
#[derive(Clone, Copy)]
pub enum Item<'a> {
    Entry(&'a Op),
    Claim(&'a Claim),
}

/// docs/spec/sync/keys.yaml, Anchored
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Node {
    by: Signer,
    anchor: u32,
    rests: u32,
    mark: Mark,
}

/// docs/spec/sync/keys.yaml, Anchored
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Mark {
    Unsettled,
    Sound(u32),
    Fallen(u32),
}

/// docs/spec/sync/keys.yaml, Anchored
const fn settle(was: Mark, under: Mark, own: Option<u32>) -> Mark {
    match (under, own) {
        (Mark::Fallen(at), Some(own)) if own < at => Mark::Fallen(own),
        (Mark::Fallen(at), _) | (_, Some(at)) => Mark::Fallen(at),
        (Mark::Sound(now), None) => Mark::Sound(now),
        (Mark::Unsettled, None) => was,
    }
}

/// docs/spec/sync/keys.yaml, Anchored, Invited
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stance {
    Added { by: Digest },
    Joined { invite: Digest },
    Removed,
}

/// docs/spec/sync/keys.yaml, Anchored
#[derive(Clone, Copy, PartialEq, Eq)]
struct Word {
    stance: Stance,
    at: u32,
    rests: u32,
}

/// docs/spec/sync/keys.yaml, Anchored, Recipient
type Named = (Seen, [u8; 32]);

/// docs/spec/sync/seal.yaml, Spans; docs/spec/sync/keys.yaml, Sender
struct Span {
    from: usize,
    until: usize,
    recipient: [u8; 32],
}

/// docs/spec/sync/keys.yaml, Anchored
#[derive(Clone, PartialEq)]
struct Stand {
    kind: Kind,
    word: Option<Word>,
    /// docs/spec/sync/keys.yaml, Anchored, Recipient
    at: Option<Named>,
}

impl Stand {
    const fn new() -> Self {
        Self {
            kind: Kind::Account,
            word: None,
            at: None,
        }
    }

    fn place(&self) -> u32 {
        self.at.as_ref().map_or_default(|(seen, _)| seen.length)
    }
}

/// docs/spec/sync/seal.yaml, Spans
#[derive(Default)]
struct Spans(Vec<Span>);

impl Spans {
    fn wrapped(&self, at: usize) -> Option<&[u8; 32]> {
        let after = self.0.partition_point(|span| span.from <= at);
        let span = self.0.get(after.checked_sub(1)?)?;
        (at < span.until).then_some(&span.recipient)
    }

    fn wrap_to(&mut self, at: usize, recipient: [u8; 32]) {
        match self.0.last_mut().filter(|span| at < span.until) {
            Some(span) if span.recipient == recipient => {
                span.until = usize::MAX;
                return;
            }
            Some(span) if span.from == at => {
                span.recipient = recipient;
                return;
            }
            Some(span) => span.until = at,
            None => {}
        }
        self.0.push(Span {
            from: at,
            until: usize::MAX,
            recipient,
        });
    }

    fn unwrap_from(&mut self, at: usize) {
        if let Some(span) = self.0.last_mut().filter(|span| at < span.until) {
            span.until = at;
        }
    }
}

/// docs/spec/sync/keys.yaml, Invited
#[derive(Clone, PartialEq, Eq)]
struct Invite {
    key: [u8; 32],
    at: u32,
    rests: u32,
    /// docs/spec/sync/keys.yaml, Invited, Trusted
    spent: Option<u32>,
}

/// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Trusted
struct Issued {
    recipient: [u8; 32],
    by: Digest,
    signer: [u8; 32],
    entry: Digest,
}

#[cfg(feature = "component")]
mod lent;
#[cfg(feature = "component")]
pub(crate) use lent::{decode_node, samples};

#[cfg(feature = "component")]
impl Node {
    /// docs/spec/sync/keys.yaml, Anchored
    pub(crate) const fn account(&self) -> &Digest {
        &self.by.account
    }

    /// docs/spec/sync/keys.yaml, Anchored
    pub(crate) const fn mark(&self) -> Mark {
        self.mark
    }
}

/// docs/spec/sync/seal.yaml, Verifier
#[derive(Default)]
struct Whole {
    wraps: BTreeMap<Digest, Spans>,
    /// docs/spec/sync/keys.yaml, Trusted
    basis: BTreeMap<Digest, Vec<Digest>>,
    issued: BTreeMap<Digest, Issued>,
    /// docs/spec/sync/keys.yaml, Anchored
    fell: BTreeMap<u32, u32>,
    /// docs/spec/sync/keys.yaml, Anchored
    dropped: BTreeMap<Digest, u32>,
    /// docs/spec/sync/keys.yaml, Anchored
    before: BTreeMap<Digest, u32>,
    removals: BTreeMap<Digest, u32>,
    /// docs/spec/sync/keys.yaml, Generation
    removing: BTreeSet<Digest>,
    dropped_at: Option<u32>,
    /// docs/spec/sync/keys.yaml, Generation
    signers: BTreeMap<([u8; 32], usize), Digest>,
}

impl Whole {
    /// docs/spec/sync/seal.yaml, Spans
    fn seated(
        &mut self,
        account: Digest,
        recipient: Option<[u8; 32]>,
        generations: usize,
        died: Option<(u32, usize, bool)>,
    ) {
        if let Some((entry, made, dropped)) = died {
            if dropped {
                self.removals.insert(account, entry);
            }
            if made < generations {
                self.wraps.entry(account).or_default().unwrap_from(made);
            }
        }
        self.removing.remove(&account);
        if let Some(recipient) = recipient {
            let newest = generations.saturating_sub(1);
            self.wraps
                .entry(account)
                .or_default()
                .wrap_to(newest, recipient);
        }
    }

    /// docs/spec/sync/keys.yaml, Trusted
    fn based(&mut self, account: Digest, basis: Option<Vec<Digest>>) {
        match basis {
            Some(basis) => self.basis.insert(account, basis),
            None => self.basis.remove(&account),
        };
    }

    /// docs/spec/sync/keys.yaml, Generation, Sealer
    fn left(&mut self, account: Digest, entry: u32, cut: usize, owes: bool) {
        self.removals.insert(account, entry);
        self.wraps.entry(account).or_default().unwrap_from(cut);
        if owes {
            self.removing.insert(account);
        }
    }
}

/// docs/spec/sync/keys.yaml, Paged
enum Kept {
    Whole(Box<Whole>),
    #[cfg(feature = "component")]
    Lent(std::rc::Rc<crate::component::Lent>),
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

/// docs/spec/sync/keys.yaml, Anchored
pub struct Moves {
    tip: Digest,
    signer: ([u8; 32], Digest),
    places: Vec<(Digest, Named)>,
    /// docs/spec/sync/keys.yaml, Anchored
    fallen: Vec<(Digest, u32)>,
    killed: BTreeSet<u32>,
    rests: u32,
    node: Option<Node>,
    /// docs/spec/sync/keys.yaml, Anchored
    #[cfg_attr(
        not(feature = "component"),
        expect(dead_code, reason = "docs/spec/sync/keys.yaml, Paged")
    )]
    spoken: Option<(Digest, bool)>,
    said: Said,
    shakes: bool,
    from: Option<u64>,
}

impl Moves {
    /// docs/spec/sync/keys.yaml, Anchored
    #[must_use]
    pub const fn kills(&self) -> bool {
        !self.fallen.is_empty()
    }
}

/// docs/spec/sync/keys.yaml, Paged, Staged
#[cfg(feature = "component")]
impl Moves {
    pub(crate) fn fallen(&self) -> &[(Digest, u32)] {
        &self.fallen
    }

    pub(crate) const fn signer(&self) -> &Digest {
        &self.signer.1
    }

    /// docs/spec/sync/keys.yaml, Anchored
    pub(crate) fn spoken(&self) -> Option<(Digest, bool, u32)> {
        self.spoken
            .map(|(member, admits)| (member, admits, self.rests))
    }
}

enum Said {
    Admits {
        member: Member,
        via: Option<Vec<Digest>>,
    },
    Joins {
        invite: Digest,
    },
    Removes {
        member: Member,
    },
    Mints {
        name: [u8; 32],
        key: [u8; 32],
        public: Public,
        digest: Digest,
    },
    Keys {
        id: [u8; KEY_ID],
        name: [u8; 32],
        public: Public,
        link: Option<Link>,
    },
    Succeeds(Succession),
    Nothing,
}

/// docs/spec/sync/seal.yaml, Verifier
pub struct Audience {
    chain: Chain,
    creator: [u8; 32],
    standings: BTreeMap<Digest, Stand>,
    /// docs/spec/sync/keys.yaml, Anchored
    nodes: BTreeMap<u32, Node>,
    signed: BTreeMap<(Digest, [u8; 32], u32), u32>,
    had: BTreeSet<Digest>,
    invites: BTreeMap<Digest, Invite>,
    count: u32,
    shaken: u32,
    /// docs/spec/sync/keys.yaml, Anchored
    killed: u32,
    /// docs/spec/sync/keys.yaml, Invited
    removes: Vec<u32>,
    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Succeeded
    succeeds: Option<Succession>,
    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Reappended
    reappended: u64,
    kept: Kept,
}

impl std::ops::Deref for Audience {
    type Target = Chain;

    fn deref(&self) -> &Chain {
        &self.chain
    }
}

/// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Anchored
fn read<'h>(held: &'h dyn Held, account: &Digest, seen: &Seen) -> Result<&'h dyn History, Refusal> {
    let behind = || Refusal::Behind {
        log: *account,
        length: seen.length,
    };
    let log = held.account(account).ok_or_else(behind)?;
    match log.agrees(seen) {
        Some(true) => Ok(log),
        Some(false) => Err(SealError::forged("an entry's anchor").into()),
        None => Err(behind()),
    }
}

/// docs/spec/sync/keys.yaml, Anchored
fn own_of(anchor: &Anchor) -> Seen {
    Seen {
        length: anchor.length,
        tip: anchor.tip,
    }
}

/// docs/spec/sync/keys.yaml, Anchored, Recipient
fn placed(log: &dyn History, seen: Seen) -> Result<Named, Refusal> {
    let recipient = log.recipient_at(seen.length).ok_or_else(|| {
        SealError::unadmitted("a recipient no generation of its account's log names")
    })?;
    Ok((seen, recipient))
}

/// docs/spec/sync/keys.yaml, Anchored
pub(crate) fn lengths(op: &Op) -> Vec<(Digest, Seen)> {
    match op {
        Op::Add {
            member,
            seen: Some(seen),
            ..
        } => vec![(member.key, seen.clone())],
        Op::Anchor { seen } => seen
            .iter()
            .map(|each| {
                let seen = Seen {
                    length: each.length,
                    tip: each.tip,
                };
                (each.account, seen)
            })
            .collect(),
        _ => Vec::new(),
    }
}

impl Audience {
    /// docs/spec/sync/seal.yaml, Verifier
    pub fn verify(entries: &[Entry], held: &dyn Held) -> Result<Self, SealError> {
        let first = entries
            .first()
            .ok_or_else(|| SealError::malformed("an empty log"))?;
        let mut audience = Self::open(first, held)?;
        audience.extend(entries, held)?;
        Ok(audience)
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Rooted
    pub fn open(first: &Entry, held: &dyn Held) -> Result<Self, SealError> {
        let mut audience = Self::start(first, Kept::Whole(Box::default()))?;
        let moves = audience.judge(first, held)?;
        audience.apply(moves);
        Ok(audience)
    }

    fn start(first: &Entry, kept: Kept) -> Result<Self, SealError> {
        let Op::Root {
            name: name @ Name::Row { .. },
            member,
            public: None,
        } = &first.body.op
        else {
            return Err(SealError::unadmitted(
                "a log whose first entry is not its root",
            ));
        };
        if member.kind != Kind::Account
            || first.body.from.is_some()
            || first.body.anchor.as_ref().map(|anchor| anchor.account) != Some(member.key)
        {
            return Err(SealError::unadmitted("a root its signer may not make"));
        }
        if !strong(&first.body.signer) {
            return Err(SealError::unadmitted("a weak signer"));
        }
        Ok(Self {
            chain: Chain::new(first.digest()?, name.clone()),
            creator: first.body.signer,
            standings: BTreeMap::new(),
            nodes: BTreeMap::new(),
            signed: BTreeMap::new(),
            had: BTreeSet::new(),
            invites: BTreeMap::new(),
            count: 0,
            shaken: 0,
            killed: 0,
            removes: Vec::new(),
            succeeds: None,
            reappended: 0,
            kept,
        })
    }

    /// docs/spec/sync/keys.yaml, Paged
    fn reach(&self, row: Row) {
        match &self.kept {
            Kept::Whole(_) => {
                let _ = row;
            }
            #[cfg(feature = "component")]
            Kept::Lent(lent) => lent.reach(row),
        }
    }

    fn keep(&mut self, effect: impl FnOnce(&mut Whole)) {
        match &mut self.kept {
            Kept::Whole(whole) => effect(whole),
            #[cfg(feature = "component")]
            Kept::Lent(_) => {}
        }
    }

    #[cfg_attr(
        not(feature = "component"),
        expect(clippy::unnecessary_wraps, reason = "docs/spec/sync/keys.yaml, Paged")
    )]
    fn whole(&self) -> Option<&Whole> {
        match &self.kept {
            Kept::Whole(whole) => Some(whole),
            #[cfg(feature = "component")]
            Kept::Lent(_) => None,
        }
    }

    /// docs/spec/sync/seal.yaml, Entries
    fn authentic(&self, entry: &Entry) -> Result<(), SealError> {
        match &self.kept {
            Kept::Whole(_) => entry.check(),
            #[cfg(feature = "component")]
            Kept::Lent(_) => Suite::decode(entry.body.suite).map(drop),
        }
    }

    fn stand(&self, account: &Digest) -> Option<&Stand> {
        self.standings.get(account).or_else(|| {
            self.reach(Row::Member(*account));
            None
        })
    }

    fn node(&self, at: u32) -> Option<&Node> {
        self.nodes.get(&at).or_else(|| {
            if at != ROOT {
                self.reach(Row::Node(at));
            }
            None
        })
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Split
    pub fn extend(&mut self, answer: &[Entry], held: &dyn Held) -> Result<(), SealError> {
        let kept = self.chain.kept(answer)?;
        for entry in &answer[kept..] {
            let moves = self.judge(entry, held)?;
            self.apply(moves);
        }
        Ok(())
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Anchored
    #[expect(clippy::too_many_lines, reason = "docs/spec/sync/keys.yaml, Anchored")]
    pub fn judge(&self, entry: &Entry, held: &dyn Held) -> Result<Moves, Refusal> {
        let tip = self.chain.follows(entry)?;
        self.authentic(entry)?;
        let anchor = entry
            .body
            .anchor
            .as_ref()
            .ok_or_else(|| SealError::malformed("an audience entry's anchor"))?;
        let from = self.reappends(entry, held)?;
        let own = own_of(anchor);
        let log = read(held, &anchor.account, &own)?;
        let device = entry.body.signer;
        if log.tenure(&device, anchor.length).is_none() {
            return Err(SealError::unadmitted("an entry signed after its signer's removal").into());
        }
        if anchor.length < self.place(&anchor.account) {
            return Err(
                SealError::unadmitted("an anchor behind its account's place in the log").into(),
            );
        }
        let places =
            std::iter::once(placed(log, own).map(|own| (anchor.account, own)))
                .chain(lengths(&entry.body.op).into_iter().map(|(account, seen)| {
                    Ok((account, placed(read(held, &account, &seen)?, seen)?))
                }))
                .collect::<Result<Vec<(Digest, Named)>, Refusal>>()?;
        let (fallen, killed) = self.falls(
            held,
            places
                .iter()
                .map(|(account, (seen, _))| (*account, seen.length)),
        );
        // docs/spec/sync/keys.yaml, Sealer
        if self.kind(&anchor.account) == Some(Kind::Sealer) {
            return Err(SealError::unadmitted("an audience entry's signer").into());
        }
        let stands = self.stood(&anchor.account)?;
        let founded = self.chain.length() > 0;
        // docs/spec/sync/keys.yaml, Anchored, Invited
        let admitted = match entry.body.op {
            Op::Root { .. } => !founded,
            Op::Invited { .. } => founded && !stands,
            _ => founded && stands,
        };
        // docs/spec/sync/keys.yaml, Succeeded
        let heir = self.heir();
        let early = heir
            && !matches!(
                entry.body.op,
                Op::Succeeds { .. } | Op::Add { .. } | Op::Key { .. }
            );
        // docs/spec/sync/keys.yaml, Anchored
        let kills = !fallen.is_empty() && !matches!(entry.body.op, Op::Anchor { .. });
        if !admitted || early || kills {
            return Err(SealError::unadmitted("an audience entry's signer").into());
        }
        // docs/spec/sync/keys.yaml, Anchored
        let by = Signer {
            account: anchor.account,
            device,
        };
        let (mut rests, mut node) = (ROOT, None);
        let said = match &entry.body.op {
            Op::Root { member, .. } => Said::Admits {
                member: member.clone(),
                via: None,
            },
            Op::Add {
                member,
                seen: Some(seen),
                via,
                public: None,
            } if matches!(member.kind, Kind::Account | Kind::Sealer) => {
                if self.stood(&member.key)? {
                    return Err(SealError::unadmitted("a member added twice").into());
                }
                // docs/spec/sync/keys.yaml, Sealer
                if member.kind == Kind::Sealer && self.chain.generations() == 0 {
                    return Err(SealError::unadmitted("a sealer before the first key").into());
                }
                if seen.length < self.place(&member.key) {
                    return Err(SealError::unadmitted(
                        "a member read short of its place in the log",
                    )
                    .into());
                }
                // docs/spec/sync/keys.yaml, Succeeded
                if heir
                    && (self.kind(&member.key).is_some()
                        || !held
                            .prior()
                            .map_or(Ok(true), |prior| prior.stood(&member.key))?)
                {
                    return Err(SealError::unadmitted("a successor's add").into());
                }
                (rests, node) = self.enter(by, anchor.length, log);
                Said::Admits {
                    member: member.clone(),
                    via: Some(based(member.key, anchor.account, via)),
                }
            }
            // docs/spec/sync/keys.yaml, Invited
            Op::Invite { key, recipient } => {
                if !strong(key) {
                    return Err(SealError::unadmitted("an invite's keys").into());
                }
                (rests, node) = self.enter(by, anchor.length, log);
                Said::Mints {
                    name: reaches(recipient)?,
                    key: *key,
                    public: recipient.clone(),
                    // docs/spec/sync/keys.yaml, Reappended
                    digest: entry.body.from.as_ref().map_or(tip, |from| from.tip),
                }
            }
            Op::Invited { invite, proof } => {
                let live = self.invite_live(invite)?;
                let invited = self
                    .invites
                    .get(invite)
                    .filter(|_| live)
                    .ok_or_else(|| SealError::unadmitted("a join of no live invite"))?;
                if !proves(&invited.key, proof, invite, &anchor.account) {
                    return Err(SealError::forged("a join's proof").into());
                }
                rests = invited.rests;
                Said::Joins { invite: *invite }
            }
            Op::Remove { member } if matches!(member.kind, Kind::Account | Kind::Sealer) => {
                if self.kind(&member.key) != Some(member.kind) || self.chose(&member.key) {
                    return Err(SealError::unadmitted("a removal of no member").into());
                }
                (rests, node) = self.enter(by, anchor.length, log);
                Said::Removes {
                    member: member.clone(),
                }
            }
            // docs/spec/sync/keys.yaml, Anchored
            Op::Key {
                id,
                recipient,
                prev,
            } if matches!(self.chain.named_as(), Name::Row { keyed: true, .. }) => {
                if anchor.length != self.place(&anchor.account) {
                    return Err(SealError::unadmitted("a key past its signer's place").into());
                }
                self.reach(Row::Id(*id));
                self.reach(Row::Name(named(recipient)));
                Said::Keys {
                    id: *id,
                    name: self.chain.fresh(id, recipient, prev.as_ref())?,
                    public: recipient.clone(),
                    link: prev.clone(),
                }
            }
            // docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Succeeded
            Op::Succeeds {
                root,
                length,
                tip,
                successions,
                generations,
            } if self.chain.length() == 1 && entry.body.signer == self.creator => {
                Said::Succeeds(Succession {
                    root: *root,
                    length: *length,
                    tip: *tip,
                    successions: *successions,
                    generations: *generations,
                })
            }
            // docs/spec/sync/keys.yaml, Anchored
            Op::Anchor { .. }
                if places.iter().skip(1).all(|(account, (seen, _))| {
                    *account != anchor.account
                        && seen.length >= self.place(account)
                        && self.kind(account) == Some(Kind::Account)
                }) =>
            {
                Said::Nothing
            }
            // docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Keyring
            _ => return Err(SealError::unadmitted("an audience entry").into()),
        };
        // docs/spec/sync/keys.yaml, Staged
        let spoken = match &said {
            Said::Admits { member, .. } => Some((member.key, true)),
            Said::Removes { member } => Some((member.key, false)),
            Said::Joins { .. } => Some((anchor.account, true)),
            _ => None,
        };
        let shakes = !fallen.is_empty()
            || spoken.is_some_and(|(account, _)| self.admits(&account))
            || places.iter().any(|(account, (seen, recipient))| {
                seen.length > self.place(account)
                    && self.admits(account)
                    && self.latest_recipient(account) != Some(recipient)
            })
            || matches!(said, Said::Keys { .. })
            || heir && matches!(said, Said::Admits { .. });
        Ok(Moves {
            tip,
            signer: (device, anchor.account),
            places,
            fallen,
            killed,
            rests,
            node,
            spoken,
            said,
            shakes,
            from,
        })
    }

    /// docs/spec/sync/keys.yaml, Anchored
    #[cfg(feature = "component")]
    pub(crate) fn name(&self, entry: &Entry, held: &dyn Held, reappended: u64) {
        let Some(anchor) = &entry.body.anchor else {
            return;
        };
        let own = own_of(anchor);
        let mut places = Vec::new();
        for (account, seen) in std::iter::once((anchor.account, own)).chain(lengths(&entry.body.op))
        {
            places.push((account, seen.length));
            if let Ok(log) = read(held, &account, &seen) {
                log.recipient_at(seen.length);
            }
            drop(self.standing_of(&account));
        }
        self.falls(held, places.into_iter());
        // docs/spec/sync/keys.yaml, Paged, Reappended
        if let (Some(from), Some(succeeds)) = (&entry.body.from, self.succeeds) {
            let (after, before) = (
                u64::from(succeeds.length).max(reappended),
                u64::from(from.length),
            );
            if after < before {
                held.skips(after, before, &|_| false);
            }
        }
        // docs/spec/sync/keys.yaml, Paged, Succeeded
        if let Op::Add { member, .. } = &entry.body.op {
            drop(self.stood(&member.key));
            held.prior()
                .filter(|_| self.heir())
                .map(|prior| prior.stood(&member.key));
        }
        if let Op::Remove { member } = &entry.body.op {
            self.stand(&member.key);
        }
        let by = Signer {
            account: anchor.account,
            device: entry.body.signer,
        };
        if matches!(
            entry.body.op,
            Op::Add { .. } | Op::Remove { .. } | Op::Invite { .. }
        ) && self.word(&by.account).is_some()
            && let Ok(log) = read(held, &by.account, &own_of(anchor))
        {
            self.enter(by, anchor.length, log);
        }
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
            self.now(&member.key) == Some(Now::Member)
        }) {
            return Err(SealError::unadmitted(
                "a re-append past a removal of a member it names",
            ));
        }
        if let Some((was, tip)) = held.reappends(from)
            && (*tip != from.tip || !crate::carries(was, &entry.body.op))
        {
            return Err(SealError::unadmitted(
                "a re-append of no entry the succeeded log holds",
            ));
        }
        Ok(Some(length))
    }

    /// docs/spec/sync/keys.yaml, Anchored, Staged
    fn falls(
        &self,
        held: &dyn Held,
        places: impl Iterator<Item = (Digest, u32)>,
    ) -> (Vec<(Digest, u32)>, BTreeSet<u32>) {
        let fallen: Vec<(Digest, u32)> = places
            .filter(|(account, to)| {
                let place = self.place(account);
                place > 0
                    && *to > place
                    && held
                        .account(account)
                        .is_some_and(|log| log.severed(place, *to))
                    && self.had(account)
            })
            .collect();
        // docs/spec/sync/keys.yaml, Anchored
        let killed = self
            .whole()
            .filter(|_| !fallen.is_empty())
            .into_iter()
            .flat_map(|_| self.nodes.iter())
            .filter(|(_, node)| {
                fallen.iter().any(|(account, to)| {
                    *account == node.by.account
                        && held.account(account).is_some_and(|log| {
                            log.tenure(&node.by.device, node.anchor)
                                .is_none_or(|until| until < u64::from(*to))
                        })
                })
            })
            .map(|(at, _)| *at)
            .collect();
        (fallen, killed)
    }

    /// docs/spec/sync/keys.yaml, Anchored
    fn fallen_by(&self, own: BTreeSet<u32>) -> BTreeSet<u32> {
        self.nodes.iter().fold(own, |mut fallen, (at, node)| {
            fallen.extend(fallen.contains(&node.rests).then_some(*at));
            fallen
        })
    }

    /// docs/spec/sync/keys.yaml, Anchored
    fn had(&self, account: &Digest) -> bool {
        self.had.contains(account) || {
            self.reach(Row::SignedBy(*account));
            false
        }
    }

    /// docs/spec/sync/keys.yaml, Anchored
    fn filed(&self, at: u32) -> Mark {
        let now = u32::try_from(self.chain.length()).unwrap_or(u32::MAX);
        match self.node(at).map_or(Mark::Sound(now), |node| node.mark) {
            Mark::Sound(length) if length >= self.killed => Mark::Sound(now),
            Mark::Sound(_) => Mark::Unsettled,
            mark => mark,
        }
    }

    /// docs/spec/sync/keys.yaml, Anchored
    fn stands_filed(&self, at: u32) -> Option<bool> {
        match self.filed(at) {
            Mark::Sound(_) => Some(true),
            Mark::Fallen(_) => Some(false),
            Mark::Unsettled => None,
        }
    }

    /// docs/spec/sync/keys.yaml, Anchored
    fn alive(&self, at: u32) -> Result<bool, Refusal> {
        let filed = self.stands_filed(at);
        let Some(whole) = self.whole() else {
            return filed.ok_or_else(|| Refusal::Unsettled {
                log: *self.chain.root(),
                node: at,
            });
        };
        Ok(!whole.fell.contains_key(&at))
    }

    /// docs/spec/sync/keys.yaml, Anchored
    fn fell(&self, at: u32) -> Option<u32> {
        match &self.kept {
            Kept::Whole(whole) => whole.fell.get(&at).copied(),
            #[cfg(feature = "component")]
            Kept::Lent(_) => match self.filed(at) {
                Mark::Fallen(length) => Some(length),
                Mark::Unsettled | Mark::Sound(_) => None,
            },
        }
    }

    /// docs/spec/sync/keys.yaml, Anchored
    pub fn claim_nodes(
        &mut self,
        nodes: impl IntoIterator<Item = u32>,
        held: &dyn Held,
    ) -> Result<(), Refusal> {
        for at in nodes {
            self.claim_node(at, held)?;
        }
        Ok(())
    }

    /// docs/spec/sync/keys.yaml, Anchored
    pub fn claim_node(&mut self, at: u32, held: &dyn Held) -> Result<bool, Refusal> {
        let node = *self
            .node(at)
            .ok_or_else(|| SealError::unadmitted("a claim of no node"))?;
        let account = node.by.account;
        let place = self.place(&account);
        let log = held.account(&account).ok_or(Refusal::Behind {
            log: account,
            length: place,
        })?;
        let own = log
            .tenure(&node.by.device, node.anchor)
            .filter(|until| *until < u64::from(place))
            .and_then(|until| match &self.kept {
                Kept::Whole(whole) => {
                    let _ = until;
                    whole.fell.get(&at).copied()
                }
                #[cfg(feature = "component")]
                Kept::Lent(lent) => lent.fell(&account, u32::try_from(until).ok()?),
            });
        let mark = settle(node.mark, self.filed(node.rests), own);
        self.nodes.insert(at, Node { mark, ..node });
        Ok(mark != node.mark)
    }

    /// docs/spec/sync/keys.yaml, Anchored
    #[must_use]
    pub fn marked(&self, account: &Digest) -> Option<bool> {
        self.word(account)
            .filter(|word| word.stance != Stance::Removed && self.admits(account))
            .map_or(Some(false), |word| self.stands_filed(word.rests))
    }

    /// docs/spec/sync/keys.yaml, Anchored
    fn enter(&self, by: Signer, anchor: u32, log: &dyn History) -> (u32, Option<Node>) {
        let from = self.word(&by.account).map_or(ROOT, |word| word.rests);
        let key = (by.account, by.device, from);
        let newest = self.signed.get(&key).copied().or_else(|| {
            self.reach(Row::Signed(by.account, by.device, from));
            None
        });
        let reused = newest.filter(|at| {
            self.node(*at).is_some_and(|node| {
                log.tenure(&by.device, node.anchor)
                    .is_some_and(|until| until >= u64::from(anchor))
            })
        });
        if let Some(at) = reused {
            return (at, None);
        }
        let node = Node {
            by,
            anchor,
            rests: from,
            mark: Mark::Unsettled,
        };
        (
            u32::try_from(self.chain.length()).unwrap_or(u32::MAX),
            Some(node),
        )
    }

    /// docs/spec/sync/keys.yaml, Anchored
    fn sound(&mut self, at: u32) {
        let length = u32::try_from(self.chain.length())
            .unwrap_or(u32::MAX)
            .saturating_add(1);
        self.nodes
            .entry(at)
            .and_modify(|node| node.mark = Mark::Sound(length));
    }

    /// docs/spec/sync/keys.yaml, Invited
    fn unremoved(&self, mint: u32) -> bool {
        self.removes.last().is_none_or(|at| mint > *at)
    }

    fn word(&self, account: &Digest) -> Option<Word> {
        self.stand(account)?.word
    }

    /// docs/spec/sync/keys.yaml, Anchored
    pub(crate) fn stood(&self, account: &Digest) -> Result<bool, Refusal> {
        self.word(account)
            .filter(|word| word.stance != Stance::Removed)
            .map_or(Ok(false), |word| self.alive(word.rests))
    }

    /// docs/spec/sync/keys.yaml, Anchored
    pub(crate) fn standing_of(&self, account: &Digest) -> Result<Option<Now>, Refusal> {
        let Some(word) = self.word(account) else {
            return Ok(None);
        };
        Ok(Some(match word.stance {
            _ if !self.alive(word.rests)? => Now::Dropped,
            Stance::Removed => Now::Gone,
            Stance::Added { .. } | Stance::Joined { .. } => Now::Member,
        }))
    }

    /// docs/spec/sync/keys.yaml, Invited
    fn live(&self, invite: &Invite) -> Result<bool, Refusal> {
        Ok(self.unended(invite) && self.alive(invite.rests)?)
    }

    /// docs/spec/sync/keys.yaml, Invited
    fn unended(&self, invite: &Invite) -> bool {
        invite.spent.is_none() && self.unremoved(invite.at)
    }

    /// docs/spec/sync/keys.yaml, Invited, Anchored
    pub(crate) fn invite_live(&self, invite: &Digest) -> Result<bool, Refusal> {
        self.reach(Row::Invite(*invite));
        self.invites
            .get(invite)
            .map_or(Ok(false), |held| self.live(held))
    }

    /// docs/spec/sync/keys.yaml, Invited, Trusted
    fn ended(&self, invite: &Invite) -> Option<u32> {
        let removed = self
            .removes
            .get(self.removes.partition_point(|at| *at <= invite.at))
            .copied();
        let died = self
            .fell(invite.rests)
            .map(|length| length.saturating_sub(1));
        [invite.spent, removed, died].into_iter().flatten().min()
    }

    /// docs/spec/sync/keys.yaml, Anchored
    fn death(&self, account: &Digest) -> Option<u32> {
        self.whole()?.dropped.get(account).copied()
    }

    /// docs/spec/sync/keys.yaml, Anchored
    fn chose(&self, account: &Digest) -> bool {
        matches!(
            self.word(account),
            Some(Word {
                stance: Stance::Removed,
                ..
            })
        )
    }

    /// docs/spec/sync/seal.yaml, Spans
    fn wrapped_at(&self, account: &Digest, at: usize) -> Option<&[u8; 32]> {
        if self
            .death(account)
            .is_some_and(|died| at >= self.chain.made_before(died))
        {
            return None;
        }
        self.whole()?.wraps.get(account)?.wrapped(at)
    }

    /// docs/spec/sync/keys.yaml, Trusted
    #[must_use]
    pub fn dead_as_held(&self, held: &dyn Logs, account: &Digest) -> bool {
        self.word(account).is_some_and(|word| {
            std::iter::successors(self.node(word.rests), |node| self.node(node.rests)).any(|node| {
                held.log(&node.by.account).is_some_and(|log| {
                    log.tenure(&node.by.device, node.anchor)
                        .is_none_or(|until| until < log.length())
                })
            })
        })
    }
}

/// docs/spec/sync/keys.yaml, Paged
pub fn pages<'a>(
    (fold, prior): (Option<&Audience>, Option<&Audience>),
    context: usize,
    rows: impl IntoIterator<Item = Item<'a>>,
) -> Vec<usize> {
    let mut read = BTreeSet::new();
    let (mut pages, mut total): (Vec<usize>, usize) = (Vec::new(), 0);
    for sent in rows {
        let mut next = total + ranges((fold, prior), sent, &mut read);
        if pages.is_empty() || next > Limits::INDEX_RANGES {
            read.clear();
            next = context + CALL + SESSION + ranges((fold, prior), sent, &mut read);
            pages.push(0);
        }
        total = next;
        if let Some(page) = pages.last_mut() {
            *page += 1;
        }
    }
    pages
}

/// docs/spec/sync/keys.yaml, Paged
type Read = BTreeSet<(usize, u32)>;

/// docs/spec/sync/keys.yaml, Paged
fn mark(of: Option<&Audience>, account: &Digest, read: &mut Read) -> usize {
    of.and_then(|of| Some((of, of.word(account)?)))
        .filter(|(_, word)| word.stance != Stance::Removed && word.rests != ROOT)
        .map_or_default(|(of, word)| {
            usize::from(read.insert((std::ptr::from_ref(of).addr(), word.rests)))
        })
}

/// docs/spec/sync/keys.yaml, Paged
fn ranges(
    (fold, prior): (Option<&Audience>, Option<&Audience>),
    sent: Item<'_>,
    read: &mut Read,
) -> usize {
    match sent {
        Item::Entry(Op::Add { member, .. }) => {
            if let Some(old) = prior {
                ADD + 2 + mark(Some(old), &member.key, read)
            } else {
                let spoken = fold.is_some_and(|fold| fold.word(&member.key).is_some());
                ADD + usize::from(spoken) + mark(fold, &member.key, read)
            }
        }
        Item::Entry(Op::Anchor { seen }) => 1 + seen.as_ref().map_or_default(|_| ADD + 1),
        Item::Entry(Op::Key { .. }) => 6,
        Item::Entry(Op::Remove { .. }) => 3,
        Item::Entry(_) => 2,
        Item::Claim(Claim::Left(_) | Claim::Node(_)) => 4,
        Item::Claim(Claim::Wrap(account, _) | Claim::Mark(account)) => {
            let known = fold.filter(|fold| fold.kind(account).is_some());
            2 + mark(known.or(prior), account, read)
        }
    }
}

/// docs/spec/sync/keys.yaml, Trusted
fn based(member: Digest, by: Digest, via: &[Digest]) -> Vec<Digest> {
    let mut basis: Vec<Digest> = via
        .iter()
        .filter(|each| **each != member)
        .copied()
        .collect();
    basis.push(by);
    basis
}

impl Audience {
    /// docs/spec/sync/keys.yaml, Anchored, Generation, Invited
    #[expect(clippy::too_many_lines, reason = "docs/spec/sync/keys.yaml, Anchored")]
    pub fn apply(&mut self, moves: Moves) {
        let Moves {
            tip,
            signer: (device, account),
            places,
            fallen,
            killed,
            rests,
            node,
            spoken: _,
            said,
            shakes,
            from,
        } = moves;
        let at = u32::try_from(self.chain.length()).unwrap_or(u32::MAX);
        let newest = self.chain.generations().checked_sub(1);
        self.moved(places);
        if let Some(node) = node {
            self.had.insert(node.by.account);
            self.signed
                .insert((node.by.account, node.by.device, node.rests), at);
            self.nodes.insert(at, node);
        }
        if !fallen.is_empty() {
            self.kill(killed, at);
        }
        match said {
            Said::Admits { member, via } => {
                let by = account;
                self.sound(rests);
                self.seat(member.key);
                self.keep(|whole| whole.based(member.key, via));
                self.speak(
                    (member.key, member.kind),
                    Word {
                        stance: Stance::Added { by },
                        at,
                        rests,
                    },
                );
            }
            Said::Joins { invite } => {
                self.seat(account);
                self.keep(|whole| {
                    let basis = whole.issued.get(&invite).map(|issued| vec![issued.by]);
                    whole.based(account, basis);
                });
                self.speak(
                    (account, Kind::Account),
                    Word {
                        stance: Stance::Joined { invite },
                        at,
                        rests,
                    },
                );
                if let Some(held) = self.invites.get_mut(&invite) {
                    held.spent = Some(at);
                }
            }
            Said::Removes { member } => {
                self.sound(rests);
                self.leave(member.key, at);
                self.speak(
                    (member.key, member.kind),
                    Word {
                        stance: Stance::Removed,
                        at,
                        rests,
                    },
                );
                // docs/spec/sync/keys.yaml, Invited
                self.removes.push(at);
            }
            Said::Mints {
                name,
                key,
                public,
                digest,
            } => {
                self.sound(rests);
                self.chain.publish(name, &public);
                self.invites.insert(
                    digest,
                    Invite {
                        key,
                        at,
                        rests,
                        spent: None,
                    },
                );
                self.keep(|whole| {
                    let issued = Issued {
                        recipient: name,
                        by: account,
                        signer: device,
                        entry: tip,
                    };
                    whole.issued.insert(digest, issued);
                });
            }
            Said::Keys {
                id,
                name,
                public,
                link,
            } => {
                self.keep(|whole| {
                    whole.removing.clear();
                    whole.before.clear();
                });
                self.chain.push(id, name, &public, link);
            }
            Said::Succeeds(succession) => self.succeeds = Some(succession),
            Said::Nothing => {}
        }
        if let Some(from) = from {
            self.reappended = from;
        }
        let newest = newest.unwrap_or_default();
        self.keep(|whole| {
            whole.signers.insert((device, newest), account);
        });
        // docs/spec/sync/keys.yaml, Staged
        if shakes {
            self.shaken = at.saturating_add(1);
        }
        self.chain.advance(tip);
    }

    fn standing(&mut self, account: Digest) -> &mut Stand {
        if !self.standings.contains_key(&account) {
            self.reach(Row::Member(account));
        }
        self.standings.entry(account).or_insert_with(Stand::new)
    }

    /// docs/spec/sync/keys.yaml, Recipient; docs/spec/sync/seal.yaml, Spans
    fn moved(&mut self, places: Vec<(Digest, Named)>) {
        let next = self.chain.generations();
        for (account, named) in places {
            let member = self.member(&account);
            let standing = self.standing(account);
            let place = standing.place();
            if named.0.length > place {
                let recipient = named.1;
                standing.at = Some(named);
                self.keep(|whole| {
                    whole.before.entry(account).or_insert(place);
                });
                if member {
                    self.keep(|whole| {
                        whole
                            .wraps
                            .entry(account)
                            .or_default()
                            .wrap_to(next, recipient);
                    });
                }
            }
        }
    }

    /// docs/spec/sync/keys.yaml, Anchored; docs/spec/sync/seal.yaml, Spans
    fn seat(&mut self, account: Digest) {
        let generations = self.chain.generations();
        let died = self
            .death(&account)
            .map(|entry| (entry, self.chain.made_before(entry), !self.chose(&account)));
        let recipient = self
            .standing(account)
            .at
            .as_ref()
            .map(|(_, recipient)| *recipient);
        self.keep(|whole| whole.seated(account, recipient, generations, died));
    }

    /// docs/spec/sync/keys.yaml, Anchored; docs/spec/sync/seal.yaml, Verifier
    fn speak(&mut self, (account, kind): (Digest, Kind), word: Word) {
        let stood = self.admits(&account);
        let standing = self.standing(account);
        standing.kind = kind;
        standing.word = Some(word);
        let stands = self.admits(&account);
        self.count = (self.count + u32::from(stands)).saturating_sub(u32::from(stood));
        self.keep(|whole| {
            whole.dropped.remove(&account);
        });
    }

    /// docs/spec/sync/keys.yaml, Anchored, Generation, Sealer
    fn kill(&mut self, own: BTreeSet<u32>, entry: u32) {
        let length = entry.saturating_add(1);
        self.killed = length;
        let fallen = self.fallen_by(own);
        let newly: Vec<(Digest, bool)> = self
            .standings
            .iter()
            .filter_map(|(account, standing)| {
                let word = standing.word?;
                fallen
                    .contains(&word.rests)
                    .then_some((*account, word.stance != Stance::Removed))
            })
            .collect();
        self.keep(|whole| {
            let before = std::mem::take(&mut whole.fell);
            whole.fell = fallen
                .iter()
                .map(|at| (*at, length))
                .chain(before)
                .collect();
            for (account, admitted) in newly {
                let first = *whole.dropped.entry(account).or_insert(entry);
                whole.dropped_at = whole.dropped_at.max(admitted.then_some(first));
            }
        });
    }

    /// docs/spec/sync/keys.yaml, Generation, Sealer
    fn leave(&mut self, account: Digest, entry: u32) {
        let next = self.chain.generations();
        let cut = self
            .death(&account)
            .map_or(next, |died| self.chain.made_before(died));
        let owes = next > 0 || self.kind(&account) == Some(Kind::Sealer);
        self.keep(|whole| whole.left(account, entry, cut, owes));
    }

    /// docs/spec/sync/keys.yaml, Anchored
    #[must_use]
    pub fn now(&self, account: &Digest) -> Option<Now> {
        self.standing_of(account).unwrap_or_default()
    }

    /// docs/spec/sync/keys.yaml, Anchored
    #[must_use]
    pub fn place(&self, account: &Digest) -> u32 {
        self.stand(account).map_or_default(Stand::place)
    }

    /// docs/spec/sync/keys.yaml, Recipient
    #[must_use]
    pub fn seen(&self, account: &Digest) -> Option<&Seen> {
        let (seen, _) = self.stand(account)?.at.as_ref()?;
        Some(seen)
    }

    /// docs/spec/sync/keys.yaml, Recipient
    #[must_use]
    pub fn latest_recipient(&self, account: &Digest) -> Option<&[u8; 32]> {
        let (_, recipient) = self.stand(account)?.at.as_ref()?;
        Some(recipient)
    }

    /// docs/spec/sync/keys.yaml, Anchored
    #[cfg(feature = "component")]
    pub(crate) fn left(&self, account: &Digest) -> Option<u32> {
        match self.word(account)? {
            Word {
                stance: Stance::Removed,
                at,
                ..
            } => Some(at),
            word => self.fell(word.rests).map(|length| length.saturating_sub(1)),
        }
    }

    #[must_use]
    pub fn kind(&self, account: &Digest) -> Option<Kind> {
        let standing = self.stand(account)?;
        standing.word.map(|_| standing.kind)
    }

    /// docs/spec/sync/keys.yaml, Anchored
    #[must_use]
    pub fn kills(&self, held: &dyn Held, account: &Digest, to: u32) -> bool {
        !self
            .falls(held, std::iter::once((*account, to)))
            .0
            .is_empty()
    }

    /// docs/spec/sync/keys.yaml, Anchored, Succeeded
    pub fn claimed<'a>(
        &'a self,
        accounts: impl IntoIterator<Item = &'a Digest>,
        invites: impl IntoIterator<Item = &'a Digest>,
        reach: u32,
    ) -> BTreeSet<u32> {
        let reached = move |at: &u32| {
            self.node(*at)
                .is_none_or(|node| node.mark >= Mark::Sound(reach))
        };
        let words = accounts
            .into_iter()
            .filter(|account| self.admits(account))
            .filter_map(|account| self.rests(account));
        let pending = invites
            .into_iter()
            .filter_map(|invite| Some(self.invites.get(invite)?.rests));
        words
            .chain(pending)
            .flat_map(|from| {
                std::iter::successors(Some(from), |at| Some(self.node(*at)?.rests))
                    .take_while(|at| !reached(at))
            })
            .collect()
    }

    /// docs/spec/sync/keys.yaml, Anchored
    pub fn dropped(&self) -> impl Iterator<Item = &Digest> + '_ {
        self.whole()
            .into_iter()
            .flat_map(|whole| whole.dropped.keys())
    }

    /// docs/spec/sync/keys.yaml, Anchored, Generation, Sealer
    #[must_use]
    pub fn dropped_at(&self) -> Option<u32> {
        self.whole()?.dropped_at
    }

    /// docs/spec/sync/seal.yaml, Verifier
    #[must_use]
    pub fn removed(&self, account: &Digest) -> Option<u64> {
        self.death(account)
            .filter(|_| !self.chose(account))
            .or_else(|| self.whole()?.removals.get(account).copied())
            .map(u64::from)
    }

    /// docs/spec/sync/peers.yaml, Room
    pub fn departed(&self) -> impl Iterator<Item = &Digest> + '_ {
        let removed = self
            .whole()
            .into_iter()
            .flat_map(|whole| whole.removals.keys());
        let left: BTreeSet<&Digest> = removed.chain(self.dropped()).collect();
        left.into_iter().filter(|account| !self.member(account))
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/peers.yaml, Room
    #[must_use]
    pub fn member(&self, account: &Digest) -> bool {
        self.now(account) == Some(Now::Member)
    }

    /// docs/spec/sync/seal.yaml, Verifier
    pub fn members(&self) -> impl Iterator<Item = Member> + '_ {
        self.standings
            .iter()
            .filter(|(account, _)| self.member(account))
            .map(|(account, standing)| Member {
                kind: standing.kind,
                key: *account,
            })
    }

    /// docs/spec/sync/keys.yaml, Staged
    #[must_use]
    pub const fn count(&self) -> u32 {
        self.count
    }

    /// docs/spec/sync/keys.yaml, Staged
    #[must_use]
    pub const fn shaken(&self) -> u32 {
        self.shaken
    }

    /// docs/spec/sync/keys.yaml, Anchored
    #[must_use]
    pub const fn killed(&self) -> u32 {
        self.killed
    }

    /// docs/spec/sync/keys.yaml, Staged
    #[must_use]
    pub fn rests(&self, account: &Digest) -> Option<u32> {
        Some(self.word(account)?.rests)
    }

    /// docs/spec/sync/keys.yaml, Anchored
    #[must_use]
    pub fn place_at_key(&self, account: &Digest) -> u32 {
        self.whole()
            .and_then(|whole| whole.before.get(account).copied())
            .unwrap_or_else(|| self.place(account))
    }

    /// docs/spec/sync/keys.yaml, Staged, Succeeded
    #[must_use]
    pub fn admits(&self, account: &Digest) -> bool {
        self.stand(account).is_some_and(|standing| {
            standing.kind == Kind::Account
                && standing
                    .word
                    .is_some_and(|word| word.stance != Stance::Removed)
        })
    }

    /// docs/spec/sync/keys.yaml, Staged
    #[must_use]
    pub fn fallen(&self, account: &Digest) -> bool {
        self.admits(account) && self.now(account) == Some(Now::Dropped)
    }

    /// docs/spec/sync/keys.yaml, Succeeded
    pub(crate) fn heir(&self) -> bool {
        self.succeeds.is_some()
            && self.chain.generations() == 0
            && matches!(self.chain.named_as(), Name::Row { keyed: true, .. })
    }

    /// docs/spec/sync/keys.yaml, Staged
    pub(crate) fn stands(&self, account: &Digest) -> Result<bool, Refusal> {
        Ok(self.admits(account) && self.stood(account)?)
    }

    /// docs/spec/sync/keys.yaml, Anchored
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn nodes(&self) -> usize {
        self.nodes.len()
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Trusted
    #[must_use]
    pub fn admitted(&self, account: &Digest) -> Option<(&Digest, u64)> {
        if !self.member(account) {
            return None;
        }
        let word = self.standings.get(account)?.word.as_ref()?;
        let by = match &word.stance {
            Stance::Added { by } => by,
            Stance::Joined { invite } => &self.whole()?.issued.get(invite)?.by,
            Stance::Removed => return None,
        };
        Some((by, u64::from(word.at)))
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Trusted
    #[must_use]
    pub fn admitted_invite(&self, account: &Digest) -> Option<&Digest> {
        self.admitted(account)?;
        match &self.standings.get(account)?.word.as_ref()?.stance {
            Stance::Joined { invite } => Some(invite),
            Stance::Added { .. } | Stance::Removed => None,
        }
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Trusted, Added
    #[must_use]
    pub fn basis(&self, account: &Digest) -> Option<&[Digest]> {
        self.whole()?.basis.get(account).map(Vec::as_slice)
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Sealer
    #[must_use]
    pub fn sealer(&self, account: &Digest) -> Option<&Digest> {
        if self.kind(account) != Some(Kind::Sealer) {
            return None;
        }
        self.admitted(account).map(|(by, _)| by)
    }

    /// docs/spec/sync/keys.yaml, Trusted
    #[must_use]
    pub fn admitted_while(&self, account: &Digest, invite: &Digest) -> bool {
        let (Some((_, at)), Some(held)) = (self.admitted(account), self.invites.get(invite)) else {
            return false;
        };
        u64::from(held.at) < at && self.ended(held).is_none_or(|ended| at <= u64::from(ended))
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
        self.issued(invite).is_some_and(|(held, issued)| {
            held.key == *key && issued.recipient == *recipient && inviter.names(&issued.by)
        })
    }

    fn issued(&self, invite: &Digest) -> Option<(&Invite, &Issued)> {
        Some((self.invites.get(invite)?, self.whole()?.issued.get(invite)?))
    }

    /// docs/spec/sync/seal.yaml, Verifier
    #[must_use]
    pub fn invite(&self, key: &[u8; 32]) -> Option<(&Digest, &[u8; 32])> {
        let (digest, _) = self
            .invites
            .iter()
            .find(|(_, held)| held.key == *key && self.live(held).unwrap_or_default())?;
        Some((digest, &self.issued(digest)?.1.recipient))
    }

    /// docs/spec/sync/seal.yaml, Verifier
    #[must_use]
    pub fn invite_at(&self, invite: &Digest) -> Option<(u64, bool)> {
        self.invites
            .get(invite)
            .map(|held| (u64::from(held.at), self.live(held).unwrap_or_default()))
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Trusted
    #[must_use]
    pub fn inviter(&self, invite: &Digest) -> Option<&Digest> {
        self.issued(invite).map(|(_, issued)| &issued.by)
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Trusted
    #[must_use]
    pub fn minted(&self, invite: &Digest) -> Option<(&Digest, &[u8; 32])> {
        self.issued(invite)
            .filter(|(_, issued)| issued.entry == *invite)
            .map(|(_, issued)| (&issued.by, &issued.signer))
    }

    /// docs/spec/sync/keys.yaml, Anchored, Invited
    pub fn unended_invites(&self) -> impl Iterator<Item = &Digest> + '_ {
        self.invites
            .iter()
            .filter(|(_, invite)| self.unended(invite))
            .map(|(digest, _)| digest)
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Invited
    pub fn escrows<'a>(
        &'a self,
        held: &'a dyn Logs,
    ) -> impl Iterator<Item = (&'a Digest, &'a [u8; 32])> + 'a {
        self.invites
            .iter()
            .filter(|(_, invite)| self.live(invite).unwrap_or_default())
            .filter_map(|(digest, _)| Some((digest, self.issued(digest)?.1)))
            .filter(|(_, issued)| {
                held.log(&issued.by)
                    .is_none_or(|log| log.device(&issued.signer))
            })
            .map(|(digest, issued)| (digest, &issued.recipient))
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Rooted
    pub fn rooted(&self, name: &Name, account: &Digest) -> Result<(), SealError> {
        // docs/spec/sync/keys.yaml, Generation
        if self.chain.generations() == 0
            && !matches!(self.chain.named_as(), Name::Row { keyed: false, .. })
        {
            return Err(SealError::unadmitted("a keyring with no key"));
        }
        if !self.chain.names(name) {
            return Err(SealError::unadmitted("a keyring named for another row"));
        }
        if !self.member(account) || self.kind(account) != Some(Kind::Account) {
            return Err(SealError::unadmitted(
                "a keyring that does not admit the account",
            ));
        }
        Ok(())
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

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Generation
    #[must_use]
    pub fn removing(&self) -> bool {
        let generations = self.chain.generations();
        self.whole().is_some_and(|whole| !whole.removing.is_empty())
            || generations > 0
                && self
                    .dropped_at()
                    .is_some_and(|at| self.chain.made_before(at) == generations)
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Staged
    #[must_use]
    pub fn wrapped(&self, account: &Digest) -> Option<&[u8; 32]> {
        self.wrapped_at(account, self.chain.generations().checked_sub(1)?)
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Recipient
    #[must_use]
    pub fn recipient(&self, id: &[u8; KEY_ID], account: &Digest) -> Option<&[u8; 32]> {
        let at = usize::try_from(self.chain.ordinal(id)?).ok()?;
        self.wrapped_at(account, at)
    }

    /// docs/spec/sync/seal.yaml, Verifier
    #[must_use]
    pub fn signs_for(&self, held: &dyn Logs, signer: &[u8; 32]) -> Option<Digest> {
        self.signer_at(held, self.chain.generations().checked_sub(1)?, signer)
    }

    /// docs/spec/sync/seal.yaml, Spans
    fn keyed_device(
        &self,
        held: &dyn Logs,
        (account, at): (&Digest, usize),
        kind: Kind,
        signer: &[u8; 32],
    ) -> bool {
        self.standings
            .get(account)
            .filter(|standing| standing.kind == kind)
            .and_then(|_| self.wrapped_at(account, at))
            .and_then(|recipient| {
                let log = held.log(account)?;
                Some((log, log.index_of(recipient)?))
            })
            .is_some_and(|(log, keyed)| log.signs(keyed, signer))
    }

    /// docs/spec/sync/seal.yaml, Spans
    fn signer_at(&self, held: &dyn Logs, at: usize, signer: &[u8; 32]) -> Option<Digest> {
        if let Some(account) = self.whole()?.signers.get(&(*signer, at)) {
            return Some(*account);
        }
        held.holders(signer)
            .into_iter()
            .rev()
            .find(|account| self.keyed_device(held, (account, at), Kind::Account, signer))
    }

    /// docs/spec/sync/seal.yaml, Spans; docs/spec/sync/keys.yaml, Sealer
    fn sealer_at(&self, held: &dyn Logs, at: usize, signer: &[u8; 32]) -> Option<Digest> {
        held.holders(signer)
            .into_iter()
            .rev()
            .find(|account| self.keyed_device(held, (account, at), Kind::Sealer, signer))
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Sender
    pub fn sender(
        &self,
        held: &dyn Logs,
        generation: (&Key, &Holder),
        id: &[u8; KEY_ID],
        record: &Sender,
    ) -> Result<Key, SealError> {
        let (key, holder) = generation;
        let at = usize::try_from(
            self.chain
                .ordinal(key.id())
                .ok_or_else(|| SealError::unadmitted("a sender record of no generation"))?,
        )
        .map_err(|_| SealError::unadmitted("a sender record of no generation"))?;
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
            &sender_message(
                self.chain.root(),
                key.id(),
                id,
                &record.writer,
                &record.wrap,
            )?,
            &record.signature,
        )?;
        unwrap(holder, self.chain.root(), id, &record.wrap)
    }

    /// docs/spec/sync/seal.yaml, Spans; docs/spec/sync/keys.yaml, Sender
    fn open_to(&self, held: &dyn Logs, at: usize, signer: &[u8; 32]) -> Option<Digest> {
        let holders = held.holders(signer);
        let covered = !holders.is_empty();
        let device = |account: &Digest| held.log(account).is_some_and(|log| log.device(signer));
        self.standings
            .keys()
            .filter(|account| !covered || device(account))
            .find(|account| {
                self.wrapped_at(account, at).is_some_and(|recipient| {
                    held.log(account)
                        .and_then(|log| Some((log, log.index_of(recipient)?)))
                        .is_none_or(|(log, keyed)| !log.superseded(keyed))
                })
            })
            .copied()
            .or_else(|| {
                (at + 1 >= self.chain.generations()
                    && (!covered
                        || holders.iter().any(|account| {
                            device(account)
                                && !self.member(account)
                                && self
                                    .whole()
                                    .is_some_and(|whole| !whole.removals.contains_key(account))
                        })))
                .then_some(*self.chain.root())
            })
    }
}
