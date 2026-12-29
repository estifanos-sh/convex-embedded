//! docs/spec/sync/keys.yaml, Anchored

use std::collections::{BTreeMap, BTreeSet};

use value::Digest;

use crate::invite::proves;
use crate::key::{KEY_ID, strong, verify};
use crate::layout::{Entry, Kind, Link, Member, Name, Op, Public, Seen, Sender};
use crate::log::{Chain, Held, Log, reaches, sender_message};
use crate::text::Fingerprint;
use crate::{Holder, Key, SealError, unwrap};

/// docs/spec/sync/keys.yaml, Anchored
#[derive(Debug)]
pub enum Refusal {
    Behind { log: Digest, length: u32 },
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
            Refusal::Behind { log, .. } => Self::behind(log),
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

/// docs/spec/sync/keys.yaml, Anchored
#[derive(Clone, Copy, PartialEq, Eq)]
struct Signer {
    account: Digest,
    device: [u8; 32],
}

/// docs/spec/sync/keys.yaml, Anchored
const ROOT: u32 = 0;

/// docs/spec/sync/keys.yaml, Anchored
struct Node {
    by: Signer,
    rests: u32,
    dead: Option<u32>,
    members: u32,
    leaves: u32,
    children: u32,
}

/// docs/spec/sync/keys.yaml, Anchored, Invited
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Leaf {
    Account(Digest),
    Invite(u32),
}

/// docs/spec/sync/keys.yaml, Anchored, Invited
#[derive(Clone, Copy)]
enum Stance {
    Added { by: Digest },
    Joined { invite: Digest },
    Removed,
}

/// docs/spec/sync/keys.yaml, Anchored
#[derive(Clone, Copy)]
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
struct Stand {
    kind: Kind,
    word: Option<Word>,
    /// docs/spec/sync/keys.yaml, Anchored, Recipient
    at: Option<Named>,
    /// docs/spec/sync/keys.yaml, Trusted
    basis: Option<Vec<Digest>>,
    wraps: Vec<Span>,
}

impl Stand {
    const fn new() -> Self {
        Self {
            kind: Kind::Account,
            word: None,
            at: None,
            basis: None,
            wraps: Vec::new(),
        }
    }

    fn place(&self) -> u32 {
        self.at.as_ref().map_or_default(|(seen, _)| seen.length)
    }

    /// docs/spec/sync/seal.yaml, Spans
    fn wrapped(&self, at: usize) -> Option<&[u8; 32]> {
        let after = self.wraps.partition_point(|span| span.from <= at);
        let span = self.wraps.get(after.checked_sub(1)?)?;
        (at < span.until).then_some(&span.recipient)
    }

    /// docs/spec/sync/seal.yaml, Spans
    fn wrap_to(&mut self, at: usize, recipient: [u8; 32]) {
        match self.wraps.last_mut().filter(|span| at < span.until) {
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
        self.wraps.push(Span {
            from: at,
            until: usize::MAX,
            recipient,
        });
    }

    /// docs/spec/sync/seal.yaml, Spans
    fn unwrap_from(&mut self, at: usize) {
        if let Some(span) = self.wraps.last_mut().filter(|span| at < span.until) {
            span.until = at;
        }
    }
}

/// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Invited
struct Invite {
    key: [u8; 32],
    recipient: [u8; 32],
    at: u32,
    rests: u32,
    by: Digest,
    signer: [u8; 32],
    /// docs/spec/sync/keys.yaml, Invited, Trusted
    spent: Option<u32>,
    /// docs/spec/sync/keys.yaml, Trusted
    entry: Digest,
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
    dead: BTreeSet<u32>,
    killed: bool,
    said: Said,
    from: Option<u64>,
}

/// docs/spec/sync/keys.yaml, Staged
impl Moves {
    #[must_use]
    pub const fn killed(&self) -> bool {
        self.killed
    }

    #[must_use]
    pub const fn removed(&self) -> Option<&Digest> {
        match &self.said {
            Said::Removes { member, .. } => Some(&member.key),
            Said::Admits { .. }
            | Said::Joins { .. }
            | Said::Mints { .. }
            | Said::Keys { .. }
            | Said::Succeeds(_)
            | Said::Nothing => None,
        }
    }

    pub fn places(&self) -> impl Iterator<Item = (&Digest, &[u8; 32])> + '_ {
        self.places
            .iter()
            .map(|(account, (_, recipient))| (account, recipient))
    }
}

enum Said {
    Admits {
        by: Signer,
        member: Member,
        via: Option<Vec<Digest>>,
    },
    Joins {
        by: Signer,
        invite: Digest,
    },
    Removes {
        by: Signer,
        member: Member,
    },
    Mints {
        by: Signer,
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
    under: BTreeSet<(u32, u32)>,
    signed: BTreeMap<(Digest, [u8; 32], u32), u32>,
    leaves: BTreeSet<(u32, Leaf)>,
    invites: BTreeMap<Digest, Invite>,
    dead: BTreeSet<u32>,
    count: usize,
    sealers: BTreeSet<Digest>,
    /// docs/spec/sync/keys.yaml, Invited
    removes: Vec<u32>,
    /// docs/spec/sync/seal.yaml, Verifier
    removals: BTreeMap<Digest, u32>,
    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Generation
    removing: BTreeSet<Digest>,
    dropped_at: Option<u32>,
    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Generation
    signers: BTreeMap<([u8; 32], usize), Digest>,
    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Succeeded
    succeeds: Option<Succession>,
    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Reappended
    reappended: u64,
}

impl std::ops::Deref for Audience {
    type Target = Chain;

    fn deref(&self) -> &Chain {
        &self.chain
    }
}

/// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Anchored
fn read<'h>(held: &'h dyn Held, account: &Digest, seen: &Seen) -> Result<&'h Log, Refusal> {
    let log = held
        .account(account)
        .filter(|log| log.root() == account)
        .ok_or(Refusal::Behind {
            log: *account,
            length: seen.length,
        })?;
    log.read(seen)?;
    Ok(log)
}

/// docs/spec/sync/keys.yaml, Anchored, Recipient
fn placed(log: &Log, seen: Seen) -> Result<Named, Refusal> {
    let recipient = log
        .recipient_at(u64::from(seen.length))
        .copied()
        .ok_or_else(|| {
            SealError::unadmitted("a recipient no generation of its account's log names")
        })?;
    Ok((seen, recipient))
}

impl Audience {
    /// docs/spec/sync/seal.yaml, Verifier
    pub fn verify(entries: &[Entry], held: &dyn Held) -> Result<Self, SealError> {
        let first = entries
            .first()
            .ok_or_else(|| SealError::malformed("an empty log"))?;
        let mut audience = Self::open(first, held)?;
        audience.extend(entries, held, &mut |_| {})?;
        Ok(audience)
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Rooted
    pub fn open(first: &Entry, held: &dyn Held) -> Result<Self, SealError> {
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
        let mut audience = Self {
            chain: Chain::new(first.digest()?, name.clone()),
            creator: first.body.signer,
            standings: BTreeMap::new(),
            nodes: BTreeMap::new(),
            under: BTreeSet::new(),
            signed: BTreeMap::new(),
            leaves: BTreeSet::new(),
            invites: BTreeMap::new(),
            dead: BTreeSet::new(),
            count: 0,
            sealers: BTreeSet::new(),
            removes: Vec::new(),
            removals: BTreeMap::new(),
            removing: BTreeSet::new(),
            dropped_at: None,
            signers: BTreeMap::new(),
            succeeds: None,
            reappended: 0,
        };
        let moves = audience.judge(first, held)?;
        audience.apply(moves);
        Ok(audience)
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Split, Staged
    pub fn extend(
        &mut self,
        answer: &[Entry],
        held: &dyn Held,
        carried: &mut dyn FnMut(&Moves),
    ) -> Result<(), SealError> {
        let kept = self.chain.kept(answer)?;
        for entry in &answer[kept..] {
            let moves = self.judge(entry, held)?;
            carried(&moves);
            self.apply(moves);
        }
        Ok(())
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Anchored
    #[expect(clippy::too_many_lines, reason = "docs/spec/sync/keys.yaml, Anchored")]
    pub fn judge(&self, entry: &Entry, held: &dyn Held) -> Result<Moves, Refusal> {
        let tip = self.chain.follows(entry)?;
        let anchor = entry
            .body
            .anchor
            .as_ref()
            .ok_or_else(|| SealError::malformed("an audience entry's anchor"))?;
        let from = self.reappends(entry, held)?;
        let own = Seen {
            length: anchor.length,
            tip: anchor.tip,
        };
        let log = read(held, &anchor.account, &own)?;
        if !log.seated_at(&entry.body.signer, anchor.length) {
            return Err(SealError::unadmitted("an entry signed after its signer's removal").into());
        }
        if anchor.length < self.place(&anchor.account) {
            return Err(
                SealError::unadmitted("an anchor behind its account's place in the log").into(),
            );
        }
        // docs/spec/sync/keys.yaml, Anchored
        let named: Vec<(Digest, Seen)> = match &entry.body.op {
            Op::Add {
                member,
                seen: Some(seen),
                ..
            } => vec![(member.key, seen.clone())],
            Op::Anchor { seen } => {
                if seen
                    .windows(2)
                    .any(|pair| pair[0].account >= pair[1].account)
                {
                    return Err(SealError::malformed("an anchor's accounts out of order").into());
                }
                seen.iter()
                    .map(|each| {
                        let seen = Seen {
                            length: each.length,
                            tip: each.tip,
                        };
                        (each.account, seen)
                    })
                    .collect()
            }
            _ => Vec::new(),
        };
        let places =
            std::iter::once(placed(log, own).map(|own| (anchor.account, own)))
                .chain(named.into_iter().map(|(account, seen)| {
                    Ok((account, placed(read(held, &account, &seen)?, seen)?))
                }))
                .collect::<Result<Vec<(Digest, Named)>, Refusal>>()?;
        let dead = self.dies(
            held,
            places
                .iter()
                .map(|(account, (seen, _))| (*account, seen.length)),
        );
        let by = Signer {
            account: anchor.account,
            device: entry.body.signer,
        };
        // docs/spec/sync/keys.yaml, Sealer
        if self.kind(&anchor.account) == Some(Kind::Sealer) {
            return Err(SealError::unadmitted("an audience entry's signer").into());
        }
        let stands = self.after(&anchor.account, &dead) == Some(Now::Member);
        let founded = self.chain.length() > 0;
        // docs/spec/sync/keys.yaml, Anchored, Invited
        let admitted = match entry.body.op {
            Op::Root { .. } => !founded,
            Op::Invited { .. } => founded && !stands,
            _ => founded && stands,
        };
        if !admitted {
            return Err(SealError::unadmitted("an audience entry's signer").into());
        }
        let said = match &entry.body.op {
            Op::Root { member, .. } => Said::Admits {
                by,
                member: member.clone(),
                via: None,
            },
            Op::Add {
                member,
                seen: Some(seen),
                via,
                public: None,
            } if matches!(member.kind, Kind::Account | Kind::Sealer) => {
                if self.after(&member.key, &dead) == Some(Now::Member) {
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
                Said::Admits {
                    by,
                    member: member.clone(),
                    via: Some(based(member.key, anchor.account, via)),
                }
            }
            // docs/spec/sync/keys.yaml, Invited
            Op::Invite { key, recipient } => {
                if !strong(key) {
                    return Err(SealError::unadmitted("an invite's keys").into());
                }
                Said::Mints {
                    by,
                    name: reaches(recipient)?,
                    key: *key,
                    public: recipient.clone(),
                    // docs/spec/sync/keys.yaml, Reappended
                    digest: entry.body.from.as_ref().map_or(tip, |from| from.tip),
                }
            }
            Op::Invited { invite, proof } => {
                let invited = self
                    .invites
                    .get(invite)
                    .filter(|held| self.live(held, &dead))
                    .ok_or_else(|| SealError::unadmitted("a join of no live invite"))?;
                if !proves(&invited.key, proof, invite, &anchor.account) {
                    return Err(SealError::forged("a join's proof").into());
                }
                Said::Joins {
                    by,
                    invite: *invite,
                }
            }
            Op::Remove { member } if matches!(member.kind, Kind::Account | Kind::Sealer) => {
                if !matches!(
                    self.after(&member.key, &dead),
                    Some(Now::Member | Now::Dropped)
                ) || self.kind(&member.key) != Some(member.kind)
                {
                    return Err(SealError::unadmitted("a removal of no member").into());
                }
                Said::Removes {
                    by,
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
                        && self.after(account, &dead) == Some(Now::Member)
                        && self.kind(account) == Some(Kind::Account)
                }) =>
            {
                Said::Nothing
            }
            // docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Keyring
            _ => return Err(SealError::unadmitted("an audience entry").into()),
        };
        let killed = dead.iter().any(|node| self.borne(*node));
        Ok(Moves {
            tip,
            signer: (entry.body.signer, anchor.account),
            places,
            dead,
            killed,
            said,
            from,
        })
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

    /// docs/spec/sync/keys.yaml, Anchored
    fn dies(&self, held: &dyn Held, places: impl Iterator<Item = (Digest, u32)>) -> BTreeSet<u32> {
        let mut queue: Vec<u32> = places
            .filter(|(account, to)| *to > self.place(account))
            .filter_map(|(account, to)| Some((account, to, held.account(&account)?)))
            .flat_map(|(account, to, log)| {
                log.dismissed(self.place(&account), to)
                    .flat_map(move |device| {
                        self.signed
                            .range((account, *device, ROOT)..=(account, *device, u32::MAX))
                            .map(|(_, node)| *node)
                    })
            })
            .collect();
        let mut dead = BTreeSet::new();
        while let Some(node) = queue.pop() {
            if dead.insert(node) {
                queue.extend(self.under(node));
            }
        }
        dead
    }

    fn under(&self, node: u32) -> impl Iterator<Item = u32> + '_ {
        self.under
            .range((node, 0)..=(node, u32::MAX))
            .map(|(_, child)| *child)
    }

    /// docs/spec/sync/keys.yaml, Anchored
    fn path(&self, from: u32) -> impl Iterator<Item = &Node> + '_ {
        std::iter::successors(self.nodes.get(&from), |node| self.nodes.get(&node.rests))
    }

    fn leaves(&self, node: u32) -> impl Iterator<Item = Leaf> + '_ {
        self.leaves
            .range((node, Leaf::Account([0; 32]))..=(node, Leaf::Invite(u32::MAX)))
            .map(|(_, leaf)| *leaf)
    }

    /// docs/spec/sync/keys.yaml, Staged, Invited
    fn borne(&self, node: u32) -> bool {
        let mut leaves = self
            .leaves
            .range((node, Leaf::Account([0; 32]))..=(node, Leaf::Invite(u32::MAX)));
        matches!(leaves.next(), Some((_, Leaf::Account(_))))
            || matches!(
                self.leaves
                    .range((node, Leaf::Invite(0))..=(node, Leaf::Invite(u32::MAX)))
                    .next_back(),
                Some((_, Leaf::Invite(mint))) if self.unremoved(*mint)
            )
    }

    /// docs/spec/sync/keys.yaml, Invited
    fn unremoved(&self, mint: u32) -> bool {
        self.removes.last().is_none_or(|at| mint > *at)
    }

    /// docs/spec/sync/keys.yaml, Anchored
    fn voided(&self, rests: u32, dead: &BTreeSet<u32>) -> bool {
        dead.contains(&rests)
            || self
                .nodes
                .get(&rests)
                .is_some_and(|node| node.dead.is_some())
    }

    fn word(&self, account: &Digest) -> Option<Word> {
        self.standings.get(account)?.word
    }

    fn after(&self, account: &Digest, dead: &BTreeSet<u32>) -> Option<Now> {
        let word = self.word(account)?;
        Some(match word.stance {
            _ if self.voided(word.rests, dead) => Now::Dropped,
            Stance::Removed => Now::Gone,
            Stance::Added { .. } | Stance::Joined { .. } => Now::Member,
        })
    }

    /// docs/spec/sync/keys.yaml, Invited
    fn live(&self, invite: &Invite, dead: &BTreeSet<u32>) -> bool {
        invite.spent.is_none() && self.unremoved(invite.at) && !self.voided(invite.rests, dead)
    }

    /// docs/spec/sync/keys.yaml, Invited, Trusted
    fn ended(&self, invite: &Invite) -> Option<u32> {
        let removed = self
            .removes
            .get(self.removes.partition_point(|at| *at <= invite.at))
            .copied();
        let died = self.nodes.get(&invite.rests).and_then(|node| node.dead);
        [invite.spent, removed, died].into_iter().flatten().min()
    }

    /// docs/spec/sync/keys.yaml, Anchored
    fn death(&self, account: &Digest) -> Option<u32> {
        self.nodes.get(&self.word(account)?.rests)?.dead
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
        self.standings.get(account)?.wrapped(at)
    }

    /// docs/spec/sync/keys.yaml, Trusted
    #[must_use]
    pub fn dead_as_held(&self, held: &dyn Held, account: &Digest) -> bool {
        self.word(account).is_some_and(|word| {
            self.path(word.rests).any(|node| {
                let by = node.by;
                held.account(&by.account).is_some_and(|log| {
                    let end = u32::try_from(log.length()).unwrap_or(u32::MAX);
                    log.dismissed(self.place(&by.account), end)
                        .any(|device| *device == by.device)
                })
            })
        })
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
            dead,
            killed: _,
            said,
            from,
        } = moves;
        let at = u32::try_from(self.chain.length()).unwrap_or(u32::MAX);
        let newest = self.chain.generations().checked_sub(1);
        self.moved(places);
        for node in dead {
            self.kill(node, at);
        }
        match said {
            Said::Admits { by, member, via } => {
                let rests = match via {
                    Some(_) => self.enter(at, by),
                    None => ROOT,
                };
                self.seat(member.key, member.kind);
                self.standing(member.key).basis = via;
                self.speak(
                    member.key,
                    Word {
                        stance: Stance::Added { by: by.account },
                        at,
                        rests,
                    },
                );
            }
            Said::Joins { by, invite } => {
                let minted = self
                    .invites
                    .get(&invite)
                    .map(|held| (held.at, held.rests, held.by));
                self.seat(by.account, Kind::Account);
                self.standing(by.account).basis = minted.map(|(_, _, minter)| vec![minter]);
                let rests = minted.map_or(ROOT, |(_, rests, _)| rests);
                self.speak(
                    by.account,
                    Word {
                        stance: Stance::Joined { invite },
                        at,
                        rests,
                    },
                );
                if let Some(held) = self.invites.get_mut(&invite) {
                    held.spent = Some(at);
                    let mint = held.at;
                    self.unleaf(rests, Leaf::Invite(mint));
                    self.collect(rests);
                }
            }
            Said::Removes { by, member } => {
                let rests = self.enter(at, by);
                self.leave(member.key, at);
                self.speak(
                    member.key,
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
                by,
                name,
                key,
                public,
                digest,
            } => {
                let rests = self.enter(at, by);
                self.chain.publish(name, &public);
                self.leaf(rests, Leaf::Invite(at));
                self.invites.insert(
                    digest,
                    Invite {
                        key,
                        recipient: name,
                        at,
                        rests,
                        by: by.account,
                        signer: by.device,
                        spent: None,
                        entry: tip,
                    },
                );
            }
            Said::Keys {
                id,
                name,
                public,
                link,
            } => {
                self.removing.clear();
                self.chain.push(id, name, &public, link);
            }
            Said::Succeeds(succession) => self.succeeds = Some(succession),
            Said::Nothing => {}
        }
        if let Some(from) = from {
            self.reappended = from;
        }
        self.signers
            .insert((device, newest.unwrap_or_default()), account);
        self.chain.advance(tip);
    }

    fn standing(&mut self, account: Digest) -> &mut Stand {
        self.standings.entry(account).or_insert_with(Stand::new)
    }

    /// docs/spec/sync/keys.yaml, Recipient; docs/spec/sync/seal.yaml, Spans
    fn moved(&mut self, places: Vec<(Digest, Named)>) {
        let next = self.chain.generations();
        for (account, named) in places {
            let member = self.member(&account);
            let standing = self.standing(account);
            if named.0.length > standing.place() {
                if member {
                    standing.wrap_to(next, named.1);
                }
                standing.at = Some(named);
            }
        }
    }

    /// docs/spec/sync/keys.yaml, Anchored; docs/spec/sync/seal.yaml, Spans
    fn seat(&mut self, account: Digest, kind: Kind) {
        let generations = self.chain.generations();
        if let Some(died) = self.death(&account) {
            if !self.chose(&account) {
                self.removals.insert(account, died);
            }
            let made = self.chain.made_before(died);
            if made < generations {
                self.standing(account).unwrap_from(made);
            }
        }
        self.removing.remove(&account);
        if kind == Kind::Sealer {
            self.sealers.insert(account);
        } else {
            self.sealers.remove(&account);
        }
        let standing = self.standing(account);
        standing.kind = kind;
        if let Some((_, recipient)) = standing.at {
            standing.wrap_to(generations.saturating_sub(1), recipient);
        }
    }

    /// docs/spec/sync/keys.yaml, Anchored
    fn enter(&mut self, at: u32, by: Signer) -> u32 {
        let from = self.word(&by.account).map_or(ROOT, |word| word.rests);
        if self.path(from).any(|node| node.by == by) {
            return from;
        }
        let node = *self
            .signed
            .entry((by.account, by.device, from))
            .or_insert(at);
        self.nodes.entry(node).or_insert(Node {
            by,
            rests: from,
            dead: None,
            members: 0,
            leaves: 0,
            children: 0,
        });
        if self.under.insert((from, node))
            && let Some(parent) = self.nodes.get_mut(&from)
        {
            parent.children += 1;
        }
        node
    }

    fn leaf(&mut self, at: u32, leaf: Leaf) {
        if self.leaves.insert((at, leaf))
            && let Some(node) = self.nodes.get_mut(&at)
        {
            node.leaves += 1;
        }
    }

    fn unleaf(&mut self, at: u32, leaf: Leaf) {
        if self.leaves.remove(&(at, leaf))
            && let Some(node) = self.nodes.get_mut(&at)
        {
            node.leaves -= 1;
        }
    }

    /// docs/spec/sync/keys.yaml, Anchored; docs/spec/sync/seal.yaml, Verifier
    fn speak(&mut self, account: Digest, word: Word) {
        let stood = self.stands(&account);
        let standing = self.standing(account);
        let account_kind = standing.kind == Kind::Account;
        let before = standing.word.replace(word);
        if let Some(before) = before {
            self.unleaf(before.rests, Leaf::Account(account));
            if stood {
                self.count -= 1;
                if let Some(node) = self.nodes.get_mut(&before.rests) {
                    node.members -= 1;
                }
            }
        }
        self.leaf(word.rests, Leaf::Account(account));
        if account_kind && !matches!(word.stance, Stance::Removed) {
            self.count += 1;
            if let Some(node) = self.nodes.get_mut(&word.rests) {
                node.members += 1;
            }
        }
        if let Some(before) = before {
            self.collect(before.rests);
        }
    }

    /// docs/spec/sync/keys.yaml, Anchored
    fn collect(&mut self, at: u32) {
        let Some(node) = self.nodes.get(&at) else {
            return;
        };
        if node.leaves > 0 || node.children > 0 {
            return;
        }
        let (by, rests) = (node.by, node.rests);
        self.nodes.remove(&at);
        self.dead.remove(&at);
        self.release(at, by, rests);
    }

    fn release(&mut self, at: u32, by: Signer, rests: u32) {
        let key = (by.account, by.device, rests);
        if self.signed.get(&key) == Some(&at) {
            self.signed.remove(&key);
        }
        if self.under.remove(&(rests, at))
            && let Some(parent) = self.nodes.get_mut(&rests)
        {
            parent.children -= 1;
        }
        self.collect(rests);
    }

    /// docs/spec/sync/keys.yaml, Anchored
    fn kill(&mut self, at: u32, entry: u32) {
        let Some(node) = self.nodes.get_mut(&at) else {
            return;
        };
        node.dead = Some(entry);
        let (by, rests, members) = (node.by, node.rests, node.members);
        if members > 0 {
            self.count -= members as usize;
            self.dropped_at = Some(entry);
        }
        self.dead.insert(at);
        self.release(at, by, rests);
    }

    /// docs/spec/sync/keys.yaml, Generation, Sealer
    fn leave(&mut self, account: Digest, entry: u32) {
        let next = self.chain.generations();
        let cut = self
            .death(&account)
            .map_or(next, |died| self.chain.made_before(died));
        self.removals.insert(account, entry);
        self.sealers.remove(&account);
        let standing = self.standing(account);
        standing.unwrap_from(cut);
        if standing.kind == Kind::Sealer || next > 0 {
            self.removing.insert(account);
        }
    }

    /// docs/spec/sync/keys.yaml, Anchored
    #[must_use]
    pub fn now(&self, account: &Digest) -> Option<Now> {
        self.after(account, &BTreeSet::new())
    }

    /// docs/spec/sync/keys.yaml, Anchored
    #[must_use]
    pub fn place(&self, account: &Digest) -> u32 {
        self.standings.get(account).map_or_default(Stand::place)
    }

    /// docs/spec/sync/keys.yaml, Recipient
    #[must_use]
    pub fn seen(&self, account: &Digest) -> Option<&Seen> {
        let (seen, _) = self.standings.get(account)?.at.as_ref()?;
        Some(seen)
    }

    /// docs/spec/sync/keys.yaml, Recipient
    #[must_use]
    pub fn latest_recipient(&self, account: &Digest) -> Option<&[u8; 32]> {
        let (_, recipient) = self.standings.get(account)?.at.as_ref()?;
        Some(recipient)
    }

    #[must_use]
    pub fn kind(&self, account: &Digest) -> Option<Kind> {
        let standing = self.standings.get(account)?;
        standing.word.map(|_| standing.kind)
    }

    /// docs/spec/sync/keys.yaml, Anchored
    #[must_use]
    pub fn drops(&self, held: &dyn Held, places: &[(Digest, u32)]) -> BTreeSet<Digest> {
        let dead = self.dies(held, places.iter().copied());
        dead.iter()
            .flat_map(|node| self.leaves(*node))
            .filter_map(|leaf| match leaf {
                Leaf::Account(account) => Some(account),
                Leaf::Invite(_) => None,
            })
            .collect()
    }

    /// docs/spec/sync/keys.yaml, Anchored
    pub fn dropped(&self) -> impl Iterator<Item = &Digest> + '_ {
        self.dead.iter().flat_map(|at| {
            self.leaves
                .range((*at, Leaf::Account([0; 32]))..=(*at, Leaf::Account([u8::MAX; 32])))
                .filter_map(|(_, leaf)| match leaf {
                    Leaf::Account(account) => Some(account),
                    Leaf::Invite(_) => None,
                })
        })
    }

    /// docs/spec/sync/keys.yaml, Anchored, Generation, Sealer
    #[must_use]
    pub fn dropped_at(&self) -> Option<u32> {
        let sealers = self.sealers.iter().filter_map(|sealer| self.death(sealer));
        sealers.chain(self.dropped_at).max()
    }

    /// docs/spec/sync/seal.yaml, Verifier
    #[must_use]
    pub fn removed(&self, account: &Digest) -> Option<u64> {
        self.death(account)
            .filter(|_| !self.chose(account))
            .or_else(|| self.removals.get(account).copied())
            .map(u64::from)
    }

    /// docs/spec/sync/peers.yaml, Room
    pub fn departed(&self) -> impl Iterator<Item = &Digest> + '_ {
        let left: BTreeSet<&Digest> = self.removals.keys().chain(self.dropped()).collect();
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

    /// docs/spec/sync/seal.yaml, Verifier
    #[must_use]
    pub const fn count(&self) -> usize {
        self.count
    }

    /// docs/spec/sync/keys.yaml, Staged
    pub(crate) fn stands(&self, account: &Digest) -> bool {
        self.member(account) && self.kind(account) == Some(Kind::Account)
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
            Stance::Joined { invite } => &self.invites.get(invite)?.by,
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
        self.standings.get(account)?.basis.as_deref()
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
        self.invites.get(invite).is_some_and(|held| {
            held.key == *key && held.recipient == *recipient && inviter.names(&held.by)
        })
    }

    /// docs/spec/sync/seal.yaml, Verifier
    #[must_use]
    pub fn invite(&self, key: &[u8; 32]) -> Option<(&Digest, &[u8; 32])> {
        self.invites
            .iter()
            .find(|(_, held)| held.key == *key && self.live(held, &BTreeSet::new()))
            .map(|(digest, held)| (digest, &held.recipient))
    }

    /// docs/spec/sync/seal.yaml, Verifier
    #[must_use]
    pub fn invite_at(&self, invite: &Digest) -> Option<(u64, bool)> {
        self.invites
            .get(invite)
            .map(|held| (u64::from(held.at), self.live(held, &BTreeSet::new())))
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Trusted
    #[must_use]
    pub fn inviter(&self, invite: &Digest) -> Option<&Digest> {
        self.invites.get(invite).map(|held| &held.by)
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Trusted
    #[must_use]
    pub fn minted(&self, invite: &Digest) -> Option<(&Digest, &[u8; 32])> {
        self.invites
            .get(invite)
            .filter(|held| held.entry == *invite)
            .map(|held| (&held.by, &held.signer))
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Invited
    pub fn escrows<'a>(
        &'a self,
        held: &'a dyn Held,
    ) -> impl Iterator<Item = (&'a Digest, &'a [u8; 32])> + 'a {
        self.invites
            .iter()
            .filter(|(_, invite)| {
                self.live(invite, &BTreeSet::new())
                    && held
                        .account(&invite.by)
                        .is_none_or(|log| log.device(&invite.signer))
            })
            .map(|(digest, invite)| (digest, &invite.recipient))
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
        !self.removing.is_empty()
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
    pub fn signs_for(&self, held: &dyn Held, signer: &[u8; 32]) -> Option<Digest> {
        self.signer_at(held, self.chain.generations().checked_sub(1)?, signer)
    }

    /// docs/spec/sync/seal.yaml, Spans
    fn keyed_device(
        &self,
        held: &dyn Held,
        (account, at): (&Digest, usize),
        kind: Kind,
        signer: &[u8; 32],
    ) -> bool {
        self.standings
            .get(account)
            .filter(|standing| standing.kind == kind)
            .and_then(|_| self.wrapped_at(account, at))
            .and_then(|recipient| {
                let log = held.account(account).filter(|log| log.root() == account)?;
                Some((log, log.index_of(recipient)?))
            })
            .is_some_and(|(log, keyed)| log.signs(keyed, signer))
    }

    /// docs/spec/sync/seal.yaml, Spans
    fn signer_at(&self, held: &dyn Held, at: usize, signer: &[u8; 32]) -> Option<Digest> {
        if let Some(account) = self.signers.get(&(*signer, at)) {
            return Some(*account);
        }
        held.holders(signer)
            .into_iter()
            .rev()
            .find(|account| self.keyed_device(held, (account, at), Kind::Account, signer))
    }

    /// docs/spec/sync/seal.yaml, Spans; docs/spec/sync/keys.yaml, Sealer
    fn sealer_at(&self, held: &dyn Held, at: usize, signer: &[u8; 32]) -> Option<Digest> {
        held.holders(signer)
            .into_iter()
            .rev()
            .find(|account| self.keyed_device(held, (account, at), Kind::Sealer, signer))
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
    fn open_to(&self, held: &dyn Held, at: usize, signer: &[u8; 32]) -> Option<Digest> {
        let holders = held.holders(signer);
        let covered = !holders.is_empty();
        let device = |account: &Digest| {
            held.account(account)
                .is_some_and(|log| log.root() == account && log.device(signer))
        };
        self.standings
            .keys()
            .filter(|account| !covered || device(account))
            .find(|account| {
                self.wrapped_at(account, at).is_some_and(|recipient| {
                    held.account(account)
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
                                && !self.removals.contains_key(account)
                        })))
                .then_some(*self.chain.root())
            })
    }
}
