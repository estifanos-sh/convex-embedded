//! docs/spec/sync/keys.yaml, Anchored

use std::collections::{BTreeMap, BTreeSet};

use value::{Digest, Domain, Hasher};

use crate::invite::proves;
use crate::key::{KEY_ID, strong, verify};
use crate::layout::{Entry, Kind, Link, Member, Name, Op, Public, Seen, Sender};
use crate::log::{Chain, Held, Log, reaches, sender_message};
use crate::text::Fingerprint;
use crate::{Holder, Key, SealError, unwrap};

/// docs/spec/sync/seal.yaml, Entries
#[derive(Clone, Debug, PartialEq)]
pub struct Recipient {
    pub member: Member,
    pub seen: Seen,
}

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
#[derive(Clone, Copy)]
struct Signer {
    account: Digest,
    device: [u8; 32],
}

/// docs/spec/sync/keys.yaml, Anchored
#[derive(Clone, Copy)]
enum Rests {
    Root,
    On(u32),
}

/// docs/spec/sync/keys.yaml, Anchored, Invited
#[derive(Clone, Copy)]
enum Says {
    Admits(Digest),
    Joins(Digest),
    Removes(Digest),
    Mints,
}

struct Node {
    by: Signer,
    rests: Rests,
    says: Says,
    dead: bool,
}

impl Node {
    const fn subject(&self) -> Option<Digest> {
        match self.says {
            Says::Admits(account) | Says::Removes(account) => Some(account),
            Says::Joins(_) => Some(self.by.account),
            Says::Mints => None,
        }
    }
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
struct Standing {
    kind: Kind,
    place: u32,
    last: Option<u32>,
    seen: Option<Named>,
    /// docs/spec/sync/keys.yaml, Trusted
    basis: Option<Vec<Digest>>,
    wraps: Vec<Span>,
}

impl Standing {
    const fn new() -> Self {
        Self {
            kind: Kind::Account,
            place: 0,
            last: None,
            seen: None,
            basis: None,
            wraps: Vec::new(),
        }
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
            Some(span) if span.recipient == recipient => return,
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
    node: u32,
    by: Digest,
    signer: [u8; 32],
    /// docs/spec/sync/keys.yaml, Invited, Trusted
    ended: Option<u32>,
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
    places: Vec<(Digest, u32)>,
    dead: BTreeSet<u32>,
    said: Said,
    from: Option<u64>,
}

enum Said {
    Admits {
        by: Signer,
        member: Member,
        via: Option<Vec<Digest>>,
        seen: Named,
    },
    Joins {
        by: Signer,
        invite: Digest,
        seen: Named,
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
        rows: Vec<(Digest, Named)>,
    },
    Succeeds(Succession),
    Nothing,
}

/// docs/spec/sync/seal.yaml, Verifier
pub struct Audience {
    chain: Chain,
    creator: [u8; 32],
    standings: BTreeMap<Digest, Standing>,
    /// docs/spec/sync/keys.yaml, Anchored
    nodes: BTreeMap<u32, Node>,
    under: BTreeSet<(u32, u32)>,
    signed: BTreeSet<(Digest, [u8; 32], u32)>,
    invites: BTreeMap<Digest, Invite>,
    open: BTreeMap<u32, Digest>,
    dropped: BTreeSet<Digest>,
    /// docs/spec/sync/seal.yaml, Verifier
    removals: BTreeMap<Digest, u32>,
    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Generation
    removing: BTreeSet<Digest>,
    dropped_at: Option<u32>,
    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Generation
    signers: BTreeMap<([u8; 32], usize), Digest>,
    /// docs/spec/sync/keys.yaml, Staged
    unfiled: BTreeSet<[u8; KEY_ID]>,
    /// docs/spec/sync/keys.yaml, Staged
    #[cfg(feature = "counters")]
    rebuilt: u64,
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
fn recipient_at(held: &dyn Held, account: &Digest, seen: &Seen) -> Result<[u8; 32], Refusal> {
    read(held, account, seen)?
        .recipient_at(u64::from(seen.length))
        .copied()
        .ok_or_else(|| {
            SealError::unadmitted("a recipient no generation of its account's log names").into()
        })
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
            signed: BTreeSet::new(),
            invites: BTreeMap::new(),
            open: BTreeMap::new(),
            dropped: BTreeSet::new(),
            removals: BTreeMap::new(),
            removing: BTreeSet::new(),
            dropped_at: None,
            signers: BTreeMap::new(),
            unfiled: BTreeSet::new(),
            #[cfg(feature = "counters")]
            rebuilt: 0,
            succeeds: None,
            reappended: 0,
        };
        let moves = audience.judge(first, held)?;
        audience.apply(moves);
        Ok(audience)
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Split, Staged
    pub fn extend(&mut self, answer: &[Entry], held: &dyn Held) -> Result<(), SealError> {
        let kept = self.chain.kept(answer)?;
        for entry in &answer[kept..] {
            let filing = match &entry.body.op {
                Op::Key { id, .. } if held.recipients(id).is_none() => Some(*id),
                _ => None,
            };
            if let Some(id) = filing {
                if self.unfiled.contains(&id) {
                    return Err(SealError::unread(id));
                }
                #[cfg(feature = "counters")]
                {
                    self.rebuilt += self.count() as u64;
                }
            }
            match self.judge(entry, held) {
                Ok(moves) => self.apply(moves),
                Err(refusal) => {
                    if let (Some(id), Refusal::Refused(SealError::Unread(_))) = (filing, &refusal) {
                        self.unfiled.insert(id);
                    }
                    return Err(refusal.into());
                }
            }
        }
        Ok(())
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Anchored
    #[expect(
        clippy::too_many_lines,
        reason = "one arm per op an audience's log holds"
    )]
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
        let mut places = vec![(anchor.account, anchor.length)];
        let by = Signer {
            account: anchor.account,
            device: entry.body.signer,
        };
        let filed = match &entry.body.op {
            Op::Add {
                member,
                seen: Some(seen),
                ..
            } => {
                places.push((member.key, seen.length));
                Vec::new()
            }
            Op::Key { id, .. } => {
                let filed = Self::filed(held, id)?;
                places.extend(filed.iter().map(|(account, seen)| (*account, seen.length)));
                filed
            }
            _ => Vec::new(),
        };
        let dead = self.dies(held, &places);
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
                seen: (own.clone(), recipient_at(held, &anchor.account, &own)?),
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
                    seen: (seen.clone(), recipient_at(held, &member.key, seen)?),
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
                    .live(invite, &dead)
                    .ok_or_else(|| SealError::unadmitted("a join of no live invite"))?;
                if !proves(&invited.key, proof, invite, &anchor.account) {
                    return Err(SealError::forged("a join's proof").into());
                }
                Said::Joins {
                    by,
                    invite: *invite,
                    seen: (own.clone(), recipient_at(held, &anchor.account, &own)?),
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
            // docs/spec/sync/keys.yaml, Staged
            Op::Key {
                id,
                recipient,
                members,
                prev,
            } if matches!(self.chain.named_as(), Name::Row { keyed: true, .. }) => {
                let name = self.chain.fresh(id, recipient, prev.as_ref())?;
                let rows = self
                    .committed(held, members, &filed, &dead)
                    .map_err(|refusal| match refusal {
                        Refusal::Refused(_) if held.recipients(id).is_none() => {
                            SealError::unread(*id).into()
                        }
                        refusal => refusal,
                    })?;
                // docs/spec/sync/keys.yaml, Anchored
                if let Some((_, (seen, _))) =
                    rows.iter().find(|(account, _)| *account == anchor.account)
                    && log
                        .recipient_at(u64::from(seen.length))
                        .and_then(|recipient| log.keyed(recipient))
                        .is_some_and(|at| at > u64::from(anchor.length))
                {
                    return Err(SealError::unadmitted(
                        "a key wrapping its signer's account past its anchor",
                    )
                    .into());
                }
                Said::Keys {
                    id: *id,
                    name,
                    public: recipient.clone(),
                    link: prev.clone(),
                    rows,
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
            Op::Anchor => Said::Nothing,
            // docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Keyring
            _ => return Err(SealError::unadmitted("an audience entry").into()),
        };
        Ok(Moves {
            tip,
            signer: (entry.body.signer, anchor.account),
            places,
            dead,
            said,
            from,
        })
    }

    /// docs/spec/sync/keys.yaml, Staged
    fn filed(held: &dyn Held, id: &[u8; KEY_ID]) -> Result<Vec<(Digest, Seen)>, Refusal> {
        let rows = held.recipients(id).unwrap_or_default();
        if rows
            .windows(2)
            .any(|pair| pair[0].member.key >= pair[1].member.key)
        {
            return Err(SealError::malformed("recipients out of order").into());
        }
        Ok(rows
            .iter()
            .filter(|row| row.member.kind == Kind::Account)
            .map(|row| (row.member.key, row.seen.clone()))
            .collect())
    }

    /// docs/spec/sync/keys.yaml, Staged, Anchored
    fn committed(
        &self,
        held: &dyn Held,
        members: &Digest,
        filed: &[(Digest, Seen)],
        dead: &BTreeSet<u32>,
    ) -> Result<Vec<(Digest, Named)>, Refusal> {
        let stands = |account: &Digest| {
            self.after(account, dead) == Some(Now::Member)
                && self.kind(account) == Some(Kind::Account)
        };
        if filed.iter().any(|(account, _)| !stands(account)) {
            return Err(SealError::forged("a key's members").into());
        }
        let mut commitment = Hasher::new(Domain::SEAL_MEMBERS);
        let mut rows = Vec::new();
        for (account, standing) in &self.standings {
            if !stands(account) {
                continue;
            }
            let seen = match filed.binary_search_by(|(filed, _)| filed.cmp(account)) {
                Ok(at) => filed.get(at).map(|(_, seen)| seen),
                Err(_) => standing.seen.as_ref().map(|(seen, _)| seen),
            }
            .ok_or_else(|| SealError::forged("a key's members"))?;
            if seen.length < standing.place {
                return Err(SealError::forged("a key's members").into());
            }
            commit(&mut commitment, *account, seen);
            rows.push((*account, (seen.clone(), recipient_at(held, account, seen)?)));
        }
        if commitment.finish() != *members {
            return Err(SealError::forged("a key's members").into());
        }
        Ok(rows)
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
    fn dies(&self, held: &dyn Held, places: &[(Digest, u32)]) -> BTreeSet<u32> {
        let mut queue: Vec<u32> = places
            .iter()
            .filter(|(account, to)| *to > self.place(account))
            .filter_map(|(account, to)| Some((*account, *to, held.account(account)?)))
            .flat_map(|(account, to, log)| {
                log.dismissed(self.place(&account), to)
                    .flat_map(move |device| {
                        self.signed
                            .range((account, *device, 0)..=(account, *device, u32::MAX))
                            .map(|(_, _, node)| *node)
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

    fn after(&self, account: &Digest, dead: &BTreeSet<u32>) -> Option<Now> {
        let at = self.standings.get(account)?.last?;
        let node = self.nodes.get(&at)?;
        Some(match node.says {
            _ if node.dead || dead.contains(&at) => Now::Dropped,
            Says::Removes(_) => Now::Gone,
            Says::Admits(_) | Says::Joins(_) | Says::Mints => Now::Member,
        })
    }

    fn live(&self, invite: &Digest, dead: &BTreeSet<u32>) -> Option<&Invite> {
        self.invites
            .get(invite)
            .filter(|held| held.ended.is_none() && !dead.contains(&held.node))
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

fn commit(hash: &mut Hasher, account: Digest, seen: &Seen) {
    hash.fixed(&[Kind::Account as u8])
        .fixed(&account)
        .fixed(&seen.length.to_le_bytes())
        .fixed(&seen.tip);
}

/// docs/spec/sync/seal.yaml, Entries
pub fn committed(recipients: &[Recipient]) -> Result<Digest, SealError> {
    let mut hash = Hasher::new(Domain::SEAL_MEMBERS);
    for pair in recipients.windows(2) {
        if pair[0].member.key >= pair[1].member.key {
            return Err(SealError::malformed("recipients out of order"));
        }
    }
    for recipient in recipients {
        commit(&mut hash, recipient.member.key, &recipient.seen);
    }
    Ok(hash.finish())
}

impl Audience {
    /// docs/spec/sync/keys.yaml, Anchored, Generation, Invited
    #[expect(
        clippy::too_many_lines,
        reason = "one arm per effect an audience's entry has"
    )]
    pub fn apply(&mut self, moves: Moves) {
        let Moves {
            tip,
            signer: (device, account),
            places,
            dead,
            said,
            from,
        } = moves;
        let at = u32::try_from(self.chain.length()).unwrap_or(u32::MAX);
        let newest = self.chain.generations().checked_sub(1);
        for (account, place) in places {
            let standing = self.standing(account);
            standing.place = standing.place.max(place);
        }
        for node in dead {
            self.kill(node, at);
        }
        match said {
            Said::Admits {
                by,
                member,
                via,
                seen,
            } => {
                let rests = self.stood(&by.account);
                let standing = self.standing(member.key);
                standing.kind = member.kind;
                standing.basis = via;
                self.seat(member.key, seen, newest);
                self.enter(at, by, rests, Says::Admits(member.key));
                self.speak(member.key, at);
            }
            Said::Joins { by, invite, seen } => {
                let node = self.invites.get(&invite).map(|held| held.node);
                let minter = self.invites.get(&invite).map(|held| held.by);
                let standing = self.standing(by.account);
                standing.kind = Kind::Account;
                standing.basis = minter.map(|minter| vec![minter]);
                self.seat(by.account, seen, newest);
                let rests = node.map_or(Rests::Root, Rests::On);
                self.enter(at, by, rests, Says::Joins(invite));
                if let Some(node) = node {
                    self.end(node, at);
                }
                self.speak(by.account, at);
            }
            Said::Removes { by, member } => {
                let rests = self.stood(&by.account);
                self.enter(at, by, rests, Says::Removes(member.key));
                self.leave(member.key, at);
                self.dropped.remove(&member.key);
                self.speak(member.key, at);
                // docs/spec/sync/keys.yaml, Invited
                while let Some((&node, _)) = self.open.first_key_value() {
                    self.end(node, at);
                }
            }
            Said::Mints {
                by,
                name,
                key,
                public,
                digest,
            } => {
                let rests = self.stood(&by.account);
                self.chain.publish(name, &public);
                self.enter(at, by, rests, Says::Mints);
                self.open.insert(at, digest);
                self.invites.insert(
                    digest,
                    Invite {
                        key,
                        recipient: name,
                        node: at,
                        by: by.account,
                        signer: by.device,
                        ended: None,
                        entry: tip,
                    },
                );
            }
            Said::Keys {
                id,
                name,
                public,
                link,
                rows,
            } => {
                let next = self.chain.generations();
                for account in std::mem::take(&mut self.removing) {
                    if self.now(&account) != Some(Now::Member) {
                        self.standing(account).unwrap_from(next);
                    }
                }
                for (account, seen) in rows {
                    let standing = self.standing(account);
                    standing.wrap_to(next, seen.1);
                    standing.seen = Some(seen);
                }
                self.unfiled.remove(&id);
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

    fn standing(&mut self, account: Digest) -> &mut Standing {
        self.standings.entry(account).or_insert_with(Standing::new)
    }

    /// docs/spec/sync/keys.yaml, Anchored
    fn stood(&self, account: &Digest) -> Rests {
        (self.standings.get(account))
            .and_then(|standing| standing.last)
            .map_or(Rests::Root, Rests::On)
    }

    /// docs/spec/sync/keys.yaml, Anchored, Recipient
    fn seat(&mut self, account: Digest, seen: Named, newest: Option<usize>) {
        self.removing.remove(&account);
        self.dropped.remove(&account);
        let standing = self.standing(account);
        if let Some(newest) = newest {
            standing.wrap_to(newest, seen.1);
        }
        standing.seen = Some(seen);
    }

    fn enter(&mut self, at: u32, by: Signer, rests: Rests, says: Says) {
        if let Rests::On(parent) = rests {
            self.under.insert((parent, at));
            // docs/spec/sync/keys.yaml, Anchored
            if !matches!(says, Says::Joins(_)) {
                self.signed.insert((by.account, by.device, at));
            }
        }
        self.nodes.insert(
            at,
            Node {
                by,
                rests,
                says,
                dead: false,
            },
        );
    }

    fn speak(&mut self, account: Digest, at: u32) {
        if let Some(before) = self.standing(account).last.replace(at) {
            self.collect(before);
        }
    }

    /// docs/spec/sync/keys.yaml, Anchored
    fn collect(&mut self, at: u32) {
        let Some(node) = self.nodes.get(&at) else {
            return;
        };
        let named = node.subject().is_some_and(|subject| {
            (self.standings.get(&subject)).is_some_and(|standing| standing.last == Some(at))
        });
        if named || self.open.contains_key(&at) || self.under(at).next().is_some() {
            return;
        }
        let Some(node) = self.nodes.remove(&at) else {
            return;
        };
        self.release(at, node.by, node.rests);
    }

    fn release(&mut self, at: u32, by: Signer, rests: Rests) {
        self.signed.remove(&(by.account, by.device, at));
        match rests {
            Rests::On(parent) => {
                self.under.remove(&(parent, at));
                self.collect(parent);
            }
            Rests::Root => {}
        }
    }

    /// docs/spec/sync/keys.yaml, Anchored
    fn kill(&mut self, at: u32, entry: u32) {
        let Some(node) = self.nodes.get_mut(&at) else {
            return;
        };
        node.dead = true;
        let (by, rests, says, subject) = (node.by, node.rests, node.says, node.subject());
        self.end(at, entry);
        if let Some(subject) = subject
            && (self.standings.get(&subject)).is_some_and(|standing| standing.last == Some(at))
        {
            if !matches!(says, Says::Removes(_)) {
                self.leave(subject, entry);
            }
            self.dropped.insert(subject);
            self.dropped_at = Some(entry);
        }
        self.release(at, by, rests);
    }

    /// docs/spec/sync/keys.yaml, Invited
    fn end(&mut self, at: u32, entry: u32) {
        let Some(invite) = self.open.remove(&at) else {
            return;
        };
        if let Some(invite) = self.invites.get_mut(&invite) {
            invite.ended = Some(entry);
        }
        self.collect(at);
    }

    /// docs/spec/sync/keys.yaml, Generation, Sealer
    fn leave(&mut self, account: Digest, entry: u32) {
        let keyed = self.chain.generations() > 0;
        let next = self.chain.generations();
        self.removals.insert(account, entry);
        let standing = self.standing(account);
        match standing.kind {
            Kind::Sealer => {
                standing.unwrap_from(next);
                self.removing.insert(account);
            }
            _ if keyed => {
                self.removing.insert(account);
            }
            _ => {}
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
        self.standings
            .get(account)
            .map_or_default(|standing| standing.place)
    }

    /// docs/spec/sync/keys.yaml, Recipient
    #[must_use]
    pub fn seen(&self, account: &Digest) -> Option<&Seen> {
        let (seen, _) = self.standings.get(account)?.seen.as_ref()?;
        Some(seen)
    }

    /// docs/spec/sync/keys.yaml, Recipient
    #[must_use]
    pub fn latest_recipient(&self, account: &Digest) -> Option<&[u8; 32]> {
        let (_, recipient) = self.standings.get(account)?.seen.as_ref()?;
        Some(recipient)
    }

    #[must_use]
    pub fn kind(&self, account: &Digest) -> Option<Kind> {
        let standing = self.standings.get(account)?;
        standing.last.map(|_| standing.kind)
    }

    /// docs/spec/sync/keys.yaml, Anchored
    #[must_use]
    pub fn drops(&self, held: &dyn Held, places: &[(Digest, u32)]) -> BTreeSet<Digest> {
        let dead = self.dies(held, places);
        dead.iter()
            .filter_map(|at| {
                let subject = self.nodes.get(at)?.subject()?;
                (self.standings.get(&subject)?.last == Some(*at)).then_some(subject)
            })
            .collect()
    }

    /// docs/spec/sync/keys.yaml, Anchored
    pub fn dropped(&self) -> impl Iterator<Item = &Digest> + '_ {
        self.dropped.iter()
    }

    /// docs/spec/sync/keys.yaml, Anchored
    #[must_use]
    pub const fn dropped_at(&self) -> Option<u32> {
        self.dropped_at
    }

    /// docs/spec/sync/seal.yaml, Verifier
    #[must_use]
    pub fn removed(&self, account: &Digest) -> Option<u64> {
        self.removals.get(account).copied().map(u64::from)
    }

    /// docs/spec/sync/peers.yaml, Room
    pub fn departed(&self) -> impl Iterator<Item = &Digest> + '_ {
        self.removals
            .keys()
            .filter(|account| self.now(account) != Some(Now::Member))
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
    pub fn count(&self) -> usize {
        self.members().count()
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
        let at = self.standings.get(account)?.last?;
        let node = self.nodes.get(&at)?;
        let by = match node.says {
            Says::Joins(invite) => &self.invites.get(&invite)?.by,
            Says::Admits(_) | Says::Removes(_) | Says::Mints => &node.by.account,
        };
        Some((by, u64::from(at)))
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Trusted
    #[must_use]
    pub fn admitted_invite(&self, account: &Digest) -> Option<&Digest> {
        let (_, at) = self.admitted(account)?;
        match &self.nodes.get(&u32::try_from(at).ok()?)?.says {
            Says::Joins(invite) => Some(invite),
            Says::Admits(_) | Says::Removes(_) | Says::Mints => None,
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
        u64::from(held.node) < at && held.ended.is_none_or(|ended| at <= u64::from(ended))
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
            .find(|(_, held)| held.ended.is_none() && held.key == *key)
            .map(|(digest, held)| (digest, &held.recipient))
    }

    /// docs/spec/sync/seal.yaml, Verifier
    #[must_use]
    pub fn invite_at(&self, invite: &Digest) -> Option<(u64, bool)> {
        self.invites
            .get(invite)
            .map(|held| (u64::from(held.node), held.ended.is_none()))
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
                invite.ended.is_none()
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

    /// docs/spec/sync/keys.yaml, Staged
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn rebuilt(&self) -> u64 {
        self.rebuilt
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Generation
    #[must_use]
    pub fn removing(&self) -> bool {
        !self.removing.is_empty()
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Staged
    #[must_use]
    pub fn wrapped(&self, account: &Digest) -> Option<&[u8; 32]> {
        self.standings
            .get(account)?
            .wrapped(self.chain.generations().checked_sub(1)?)
    }

    /// docs/spec/sync/seal.yaml, Verifier; docs/spec/sync/keys.yaml, Recipient
    #[must_use]
    pub fn recipient(&self, id: &[u8; KEY_ID], account: &Digest) -> Option<&[u8; 32]> {
        let at = usize::try_from(self.chain.ordinal(id)?).ok()?;
        self.standings.get(account)?.wrapped(at)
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
            .and_then(|standing| standing.wrapped(at))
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
            .iter()
            .filter(|(account, _)| !covered || device(account))
            .find(|(account, standing)| {
                standing.wrapped(at).is_some_and(|recipient| {
                    held.account(account)
                        .and_then(|log| Some((log, log.index_of(recipient)?)))
                        .is_none_or(|(log, keyed)| !log.superseded(keyed))
                })
            })
            .map(|(account, _)| *account)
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
