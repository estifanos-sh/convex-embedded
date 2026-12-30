//! docs/spec/sync/keys.yaml, Paged, Staged; docs/engineering/shape.yaml, Engines

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use value::{Digest, Reader, Refusal as Unread, Writer};

pub use crate::audience::Row;
use crate::audience::{Audience, Mark, Now, Refusal, Succession, decode_node, lengths};
use crate::key::KEY_ID;
use crate::layout::{Entry, Kind, Member, Name, Op, Seen};
use crate::log::{Held, History, tenures};
use crate::staging::{Claim, Prior, Stage};
use crate::{SealError, suite};

#[cfg(target_family = "wasm")]
mod abi;
mod wire;
pub use wire::{request, served};

/// docs/spec/sync/keys.yaml, Paged, Succeeded
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Ref {
    Fold(Row),
    Entry(Digest, u32),
    Tenure(Digest, [u8; 32], u32),
    Severed(Digest, u32, u32),
    Recipient(Digest, u32),
    Succeeded(u32),
    Removes(u32, u32),
    Stage([u8; KEY_ID]),
    Claim([u8; KEY_ID], Digest),
    Fell(Digest, u32),
    Word(Digest, u32),
    Past(Digest, u32),
    Prior(u32),
    Prefix(u32),
}

/// docs/spec/sync/keys.yaml, Paged
pub type Rows = Vec<(Ref, Vec<Vec<u8>>)>;

/// docs/spec/sync/keys.yaml, Paged
#[derive(Clone, Default)]
pub struct Lent {
    rows: BTreeMap<Ref, Vec<Vec<u8>>>,
    asked: RefCell<BTreeSet<Ref>>,
}

impl Lent {
    fn lend(&mut self, rows: Rows) {
        self.rows.extend(rows);
        self.asked.get_mut().clear();
    }

    fn rows(&self, of: Ref) -> Option<&[Vec<u8>]> {
        let rows = self.rows.get(&of);
        if rows.is_none() {
            self.asked.borrow_mut().insert(of);
        }
        rows.map(Vec::as_slice)
    }

    fn first<T>(&self, of: Ref, decode: fn(&mut Reader<'_>) -> Result<T, Unread>) -> Option<T> {
        row(self.rows(of)?.first()?, decode).ok()
    }

    pub(crate) fn reach(&self, of: Row) {
        self.rows(Ref::Fold(of));
    }

    /// docs/spec/sync/keys.yaml, Anchored
    pub(crate) fn fell(&self, account: &Digest, until: u32) -> Option<u32> {
        self.first(Ref::Fell(*account, until), length_of)
    }

    pub(crate) fn fold(&self) -> impl Iterator<Item = (&Row, &[u8])> + '_ {
        self.rows.iter().flat_map(|(of, rows)| {
            let row = match of {
                Ref::Fold(row) => Some(row),
                _ => None,
            };
            row.into_iter()
                .flat_map(move |row| rows.iter().map(move |bytes| (row, bytes.as_slice())))
        })
    }

    fn asks(&self) -> Vec<Ref> {
        self.asked.borrow().iter().copied().collect()
    }
}

fn length_of(input: &mut Reader<'_>) -> Result<u32, Unread> {
    input.u32()
}

fn fall_row(length: u32) -> Vec<u8> {
    encoded(&mut |out| out.u32(length))
}

/// docs/spec/sync/keys.yaml, Anchored, Succeeded
fn entry_row(admitted: u32, word: Option<(bool, u32)>) -> Vec<u8> {
    encoded(&mut |out| {
        out.u32(admitted);
        out.option(word.as_ref(), &mut |out, (admits, rests)| {
            out.bool(*admits);
            out.u32(*rests);
        });
    })
}

fn decode_entry_row(input: &mut Reader<'_>) -> Result<(u32, Option<(bool, u32)>), Unread> {
    let admitted = input.u32()?;
    let word = input.option(&mut |input| Ok((input.bool()?, input.u32()?)))?;
    Ok((admitted, word))
}

/// docs/spec/sync/keys.yaml, Succeeded
struct Heir<'l> {
    lent: &'l Lent,
    root: Digest,
    length: u32,
}

impl Heir<'_> {
    fn word(&self, account: &Digest) -> Option<(bool, u32)> {
        let of = Ref::Word(*account, self.length);
        let Some(rows) = self.lent.rows(of) else {
            return Some((true, 0));
        };
        row(rows.first()?, decode_entry_row).ok()?.1
    }
}

impl Prior for Heir<'_> {
    fn named(&self, account: &Digest) -> bool {
        self.word(account).is_some_and(|(admits, _)| admits)
    }

    fn fell(&self, account: &Digest) -> Result<bool, Refusal> {
        let Some((true, rests @ 1..)) = self.word(account) else {
            return Ok(false);
        };
        let old = self.lent.first(Ref::Prior(rests), decode_node);
        match old.map(|(_, node)| node.mark()) {
            None => Ok(false),
            Some(Mark::Fallen(length)) => Ok(length <= self.length),
            Some(Mark::Sound(length)) if length >= self.length => Ok(false),
            Some(Mark::Sound(_) | Mark::Unsettled) => Err(Refusal::Unsettled {
                log: self.root,
                node: rests,
            }),
        }
    }

    fn signed(&self, account: &Digest) -> bool {
        self.lent
            .rows(Ref::Past(*account, self.length))
            .is_none_or(|rows| !rows.is_empty())
    }

    fn admitted(&self) -> u32 {
        self.lent
            .first(Ref::Prefix(self.length), decode_entry_row)
            .map_or_default(|(admitted, _)| admitted)
    }
}

struct Book<'l> {
    account: Digest,
    lent: &'l Lent,
}

impl History for Book<'_> {
    fn agrees(&self, seen: &Seen) -> Option<bool> {
        if seen.length == 0 {
            return Some(false);
        }
        let Some(rows) = self.lent.rows(Ref::Entry(self.account, seen.length)) else {
            return Some(true);
        };
        let digest = suite::read(rows.first()?, Entry::decode).and_then(|entry| entry.digest());
        Some(digest.is_ok_and(|digest| digest == seen.tip))
    }

    fn tenure(&self, device: &[u8; 32], length: u32) -> Option<u64> {
        let of = Ref::Tenure(self.account, *device, length);
        let Some(rows) = self.lent.rows(of) else {
            return Some(u64::MAX);
        };
        rows.iter()
            .filter_map(|bytes| row(bytes, Tenure::decode).ok())
            .find(|held| held.from < u64::from(length) && u64::from(length) <= held.until)
            .map(|held| held.until)
    }

    fn severed(&self, after: u32, before: u32) -> bool {
        let stretch = u64::from(after)..u64::from(before);
        self.lent
            .rows(Ref::Severed(self.account, after, before))
            .is_none_or(|rows| {
                rows.iter()
                    .filter_map(|bytes| row(bytes, Tenure::decode).ok())
                    .any(|held| stretch.contains(&held.until))
            })
    }

    fn recipient_at(&self, length: u32) -> Option<[u8; 32]> {
        let of = Ref::Recipient(self.account, length);
        let Some(rows) = self.lent.rows(of) else {
            return Some([0; 32]);
        };
        rows.first()?.as_slice().try_into().ok()
    }
}

struct Books<'l> {
    named: BTreeMap<Digest, Book<'l>>,
    succeeded: BTreeMap<u32, (Op, Digest)>,
    heir: Option<Heir<'l>>,
    lent: &'l Lent,
}

impl<'l> Books<'l> {
    fn open(lent: &'l Lent, head: Option<&Head>, entries: &[Entry], claims: &[Claim]) -> Self {
        let claimed = claims.iter().filter_map(Claim::node).filter_map(|at| {
            let (_, node) = lent.first(Ref::Fold(Row::Node(at)), decode_node)?;
            Some(*node.account())
        });
        let named = entries
            .iter()
            .flat_map(|entry| {
                let signer = entry.body.anchor.as_ref().map(|anchor| anchor.account);
                let named = lengths(&entry.body.op)
                    .into_iter()
                    .map(|(account, _)| account);
                signer.into_iter().chain(named)
            })
            .chain(claimed)
            .map(|account| (account, Book { account, lent }))
            .collect();
        let succeeded = entries
            .iter()
            .filter_map(|entry| {
                let from = entry.body.from.as_ref()?;
                let rows = lent.rows(Ref::Succeeded(from.length))?;
                let was = suite::read(rows.first()?, Entry::decode).ok()?;
                let digest = was.digest().ok()?;
                Some((from.length, (was.body.op, digest)))
            })
            .collect();
        // docs/spec/sync/keys.yaml, Succeeded
        let succeeds = head
            .and_then(|head| head.succeeds)
            .map(|succeeds| (succeeds.root, succeeds.length))
            .or_else(|| {
                entries.iter().find_map(|entry| match entry.body.op {
                    Op::Succeeds { root, length, .. } => Some((root, length)),
                    _ => None,
                })
            });
        Self {
            named,
            succeeded,
            heir: succeeds.map(|(root, length)| Heir { lent, root, length }),
            lent,
        }
    }
}

impl Held for Books<'_> {
    fn account(&self, root: &Digest) -> Option<&dyn History> {
        self.named.get(root).map(|book| book as &dyn History)
    }

    fn reappends(&self, from: &Seen) -> Option<(&Op, &Digest)> {
        self.succeeded
            .get(&from.length)
            .map(|(op, digest)| (op, digest))
    }

    fn prior(&self) -> Option<&dyn Prior> {
        self.heir.as_ref().map(|heir| heir as &dyn Prior)
    }

    fn skips(&self, after: u64, before: u64, names: &dyn Fn(&Member) -> bool) -> bool {
        let count = |of: u64| u32::try_from(of).unwrap_or(u32::MAX);
        let of = Ref::Removes(count(after), count(before));
        self.lent.rows(of).unwrap_or_default().iter().any(|bytes| {
            suite::read(bytes, Entry::decode)
                .is_ok_and(|entry| matches!(&entry.body.op, Op::Remove { member } if names(member)))
        })
    }
}

/// docs/spec/sync/keys.yaml, Paged
#[derive(Clone)]
pub struct Head {
    pub name: Name,
    pub creator: [u8; 32],
    pub root: Digest,
    pub tip: Digest,
    pub length: u32,
    pub generations: u32,
    pub suite: u32,
    pub admitted: u32,
    pub shaken: u32,
    pub killed: u32,
    pub removed: Option<u32>,
    pub succeeds: Option<Succession>,
    pub reappended: u64,
}

impl Head {
    pub fn encode(&self, out: &mut Writer) {
        self.name.encode(out);
        out.raw(&self.creator);
        out.raw(&self.root);
        out.raw(&self.tip);
        out.u32(self.length);
        out.u32(self.generations);
        out.u32(self.suite);
        out.u32(self.admitted);
        out.u32(self.shaken);
        out.u32(self.killed);
        out.option(self.removed.as_ref(), &mut |out, at| out.u32(*at));
        out.option(self.succeeds.as_ref(), &mut |out, succeeds| {
            out.raw(&succeeds.root);
            out.u32(succeeds.length);
            out.raw(&succeeds.tip);
            out.u32(succeeds.successions);
            out.u32(succeeds.generations);
        });
        out.u64(self.reappended);
    }

    pub fn decode(input: &mut Reader<'_>) -> Result<Self, Unread> {
        Ok(Self {
            name: Name::decode(input)?,
            creator: input.array()?,
            root: input.array()?,
            tip: input.array()?,
            length: input.u32()?,
            generations: input.u32()?,
            suite: input.u32()?,
            admitted: input.u32()?,
            shaken: input.u32()?,
            killed: input.u32()?,
            removed: input.option(&mut |input| input.u32())?,
            succeeds: input.option(&mut |input| {
                Ok(Succession {
                    root: input.array()?,
                    length: input.u32()?,
                    tip: input.array()?,
                    successions: input.u32()?,
                    generations: input.u32()?,
                })
            })?,
            reappended: input.u64()?,
        })
    }
}

/// docs/spec/sync/keys.yaml, Anchored
#[derive(Clone, Copy)]
pub struct Tenure {
    pub device: [u8; 32],
    pub from: u64,
    pub until: u64,
}

impl Tenure {
    pub fn encode(&self, out: &mut Writer) {
        out.raw(&self.device);
        out.u64(self.from);
        out.u64(self.until);
    }

    pub fn decode(input: &mut Reader<'_>) -> Result<Self, Unread> {
        Ok(Self {
            device: input.array()?,
            from: input.u64()?,
            until: input.u64()?,
        })
    }
}

/// docs/spec/sync/keys.yaml, Paged
pub enum Put {
    Member {
        account: Digest,
        row: Vec<u8>,
    },
    Node {
        at: u32,
        account: Digest,
        device: [u8; 32],
        rests: u32,
        row: Vec<u8>,
    },
    Invite {
        entry: Digest,
        row: Vec<u8>,
    },
    Stage {
        id: [u8; KEY_ID],
        stage: Stage,
        keyed: bool,
    },
    Fall {
        account: Digest,
        place: u32,
        row: Vec<u8>,
    },
    Entry {
        at: u32,
        account: Digest,
        member: Option<Digest>,
        name: Option<[u8; 32]>,
        row: Vec<u8>,
    },
}

/// docs/spec/sync/keys.yaml, Staged
#[must_use]
pub fn staging(id: &[u8; KEY_ID], stage: Stage, keyed: bool) -> Vec<u8> {
    encoded(&mut |out| {
        out.raw(id);
        out.u32(stage.base);
        out.u32(stage.claims);
        out.bool(keyed);
    })
}

fn decode_staging(input: &mut Reader<'_>) -> Result<([u8; KEY_ID], Stage, bool), Unread> {
    let id = input.array()?;
    let stage = Stage {
        base: input.u32()?,
        claims: input.u32()?,
    };
    Ok((id, stage, input.bool()?))
}

/// docs/spec/sync/contracts.yaml, Stored
#[must_use]
pub fn samples() -> Vec<(&'static str, Vec<u8>)> {
    let head = |name: Name| {
        let succeeds = Succession {
            root: [4; 32],
            length: 5,
            tip: [6; 32],
            successions: 7,
            generations: 8,
        };
        let head = Head {
            name,
            creator: [1; 32],
            root: [2; 32],
            tip: [3; 32],
            length: 9,
            generations: 10,
            suite: 11,
            admitted: 12,
            shaken: 13,
            killed: 16,
            removed: Some(14),
            succeeds: Some(succeeds),
            reappended: 15,
        };
        encoded(&mut |out| head.encode(out))
    };
    let stage = Stage { base: 1, claims: 2 };
    let mut samples = vec![
        (
            "keyrings.fold",
            head(Name::Row {
                table: "issues".to_owned(),
                row: "issue".to_owned(),
                keyed: true,
            }),
        ),
        (
            "keyrings.fold",
            head(Name::Account {
                user: "user".to_owned(),
            }),
        ),
        ("falls.fold", fall_row(3)),
        ("entries.fold", entry_row(4, Some((true, 5)))),
        ("entries.fold", entry_row(6, None)),
        ("stagings.fold", staging(&[7; KEY_ID], stage, true)),
    ];
    samples.extend(crate::audience::samples());
    samples
}

pub(crate) fn encoded(write: &mut dyn FnMut(&mut Writer)) -> Vec<u8> {
    let mut out = Writer::new();
    write(&mut out);
    out.finish()
}

pub(crate) fn row<T>(
    bytes: &[u8],
    decode: fn(&mut Reader<'_>) -> Result<T, Unread>,
) -> Result<T, SealError> {
    let mut input = Reader::new(bytes);
    let read = decode(&mut input).map_err(SealError::layout)?;
    input.finish().map_err(SealError::layout)?;
    Ok(read)
}

/// docs/spec/sync/keys.yaml, Paged, Staged
pub enum Call {
    Judge {
        head: Option<Head>,
        entries: Vec<Vec<u8>>,
        staging: [u8; KEY_ID],
        claims: Vec<Claim>,
    },
    Stands {
        head: Head,
        account: Digest,
    },
    Live {
        head: Head,
        invite: Digest,
    },
    Account {
        entry: Vec<u8>,
        at: u64,
        open: Vec<Tenure>,
    },
}

/// docs/spec/sync/keys.yaml, Anchored, Staged
pub enum Answer {
    Asks(Vec<Ref>),
    Ordered {
        head: Box<Head>,
        put: Vec<Put>,
    },
    Stands {
        now: Option<Now>,
        sealer: bool,
        place: u32,
        recipient: Option<[u8; 32]>,
        /// docs/spec/sync/keys.yaml, Anchored
        left: Option<u32>,
    },
    Live(bool),
    /// docs/spec/sync/keys.yaml, Anchored
    Unsettled {
        node: u32,
        until: u32,
    },
    Tenures(Vec<Tenure>),
    Refused(Refused),
}

/// docs/spec/sync/keys.yaml, Anchored, Staged
#[derive(Debug)]
pub enum Refused {
    Behind { log: Digest, length: u32 },
    Unsettled { log: Digest, node: u32 },
    Unsuited(u32),
    Unstaged,
    Invalid(String),
}

impl From<Refusal> for Refused {
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn from(refusal: Refusal) -> Self {
        match refusal {
            Refusal::Behind { log, length } => Self::Behind { log, length },
            Refusal::Unsettled { log, node } => Self::Unsettled { log, node },
            Refusal::Unsuited(suite) => Self::Unsuited(suite),
            Refusal::Refused(error) => Self::from(error),
        }
    }
}

impl From<SealError> for Refused {
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn from(error: SealError) -> Self {
        Self::Invalid(error.to_string())
    }
}

/// docs/spec/sync/keys.yaml, Paged
pub struct Session {
    call: Call,
    lent: Rc<Lent>,
}

impl Session {
    #[must_use]
    pub fn new(call: Call) -> Self {
        Self {
            call,
            lent: Rc::default(),
        }
    }

    /// docs/spec/sync/keys.yaml, Paged
    pub fn lend(&mut self, rows: Rows) -> Answer {
        Rc::make_mut(&mut self.lent).lend(rows);
        let lent = &self.lent;
        let answer = match &self.call {
            Call::Judge {
                head,
                entries,
                staging,
                claims,
            } => judged(lent, head.as_ref(), entries, (*staging, claims)),
            Call::Stands { head, account } => stands(lent, head, account),
            Call::Live { head, invite } => live(lent, head, invite),
            Call::Account { entry, at, open } => account(entry, *at, open),
        };
        let asked = lent.asks();
        if asked.is_empty() {
            answer.unwrap_or_else(Answer::Refused)
        } else {
            Answer::Asks(asked)
        }
    }
}

/// docs/spec/sync/keys.yaml, Succeeded
pub fn healed(
    rows: Rows,
    (root, length): (Digest, u32),
    [carried, left, fell]: [&[Digest]; 3],
) -> Result<Result<bool, Refused>, Vec<Ref>> {
    let mut held = Lent::default();
    held.lend(rows);
    let prior = Heir {
        lent: &held,
        root,
        length,
    };
    let ordered = prior.ordered(carried, left, fell).map_err(Refused::from);
    let asked = held.asks();
    if asked.is_empty() {
        Ok(ordered)
    } else {
        Err(asked)
    }
}

/// docs/spec/sync/keys.yaml, Anchored
const fn unsettled(head: &Head, node: u32) -> Answer {
    Answer::Unsettled {
        node,
        until: head.killed,
    }
}

fn live(lent: &Rc<Lent>, head: &Head, invite: &Digest) -> Result<Answer, Refused> {
    match Audience::lend(head, lent)?.invite_live(invite) {
        Err(Refusal::Unsettled { node, .. }) => Ok(unsettled(head, node)),
        live => Ok(Answer::Live(live?)),
    }
}

fn stands(lent: &Rc<Lent>, head: &Head, account: &Digest) -> Result<Answer, Refused> {
    let audience = Audience::lend(head, lent)?;
    let now = match audience.standing_of(account) {
        Err(Refusal::Unsettled { node, .. }) => return Ok(unsettled(head, node)),
        now => now?,
    };
    Ok(Answer::Stands {
        now,
        sealer: audience.kind(account) == Some(Kind::Sealer),
        place: audience.place(account),
        recipient: audience.latest_recipient(account).copied(),
        left: audience.left(account),
    })
}

/// docs/spec/sync/keys.yaml, Anchored, Staged
type Staged<'c> = ([u8; KEY_ID], &'c [Claim]);

/// docs/spec/sync/keys.yaml, Anchored, Staged, Paged
fn judged(
    lent: &Rc<Lent>,
    head: Option<&Head>,
    entries: &[Vec<u8>],
    staged: Staged<'_>,
) -> Result<Answer, Refused> {
    let entries = entries
        .iter()
        .map(|entry| suite::read(entry, Entry::decode))
        .collect::<Result<Vec<_>, _>>()?;
    let books = Books::open(lent, head, &entries, staged.1);
    let mut audience = match head {
        Some(head) => Audience::lend(head, lent)?,
        None => Audience::lend_root(
            entries
                .first()
                .ok_or_else(|| SealError::malformed("a call of no keyring"))?,
            lent,
        )?,
    };
    // docs/spec/sync/keys.yaml, Anchored
    audience.claim_nodes(staged.1.iter().filter_map(Claim::node), &books)?;
    let mut put = Vec::new();
    let mut keyed = false;
    let mut reappended = audience.reappended();
    for entry in &entries {
        audience.name(entry, &books, reappended);
        if let Some(from) = &entry.body.from {
            reappended = u64::from(from.length);
        }
        // docs/spec/sync/keys.yaml, Paged
        if !lent.asks().is_empty() {
            continue;
        }
        let moves = audience.judge(entry, &books)?;
        if let Some(from) = &entry.body.from
            && books.reappends(from).is_none()
        {
            return Err(
                SealError::unadmitted("a re-append of no entry the succeeded log holds").into(),
            );
        }
        let mut name = None;
        if let Op::Key { id, recipient, .. } = &entry.body.op {
            let stage = filed(&audience, lent, books.prior(), (*id, staged.1))?;
            if !stage.keys(&audience, books.prior()) {
                return Err(Refused::Unstaged);
            }
            put.push(Put::Stage {
                id: *id,
                stage,
                keyed: true,
            });
            keyed = true;
            name = Some(suite::named(recipient));
        }
        if !lent.asks().is_empty() {
            continue;
        }
        let at =
            u32::try_from(audience.length()).map_err(|_| SealError::limit("a log's length"))?;
        put.extend(moves.fallen().iter().map(|(account, place)| Put::Fall {
            account: *account,
            place: *place,
            row: fall_row(at.saturating_add(1)),
        }));
        let account = *moves.signer();
        let spoken = moves.spoken();
        audience.apply(moves);
        put.push(Put::Entry {
            at,
            account,
            member: spoken.map(|(member, ..)| member),
            name,
            row: entry_row(
                audience.count(),
                spoken.map(|(_, admits, rests)| (admits, rests)),
            ),
        });
    }
    if !keyed && staged.1.iter().any(|claim| claim.account().is_some()) {
        if audience.spent(&staged.0) {
            return Err(SealError::unadmitted("a staging of a generation the log holds").into());
        }
        put.push(Put::Stage {
            id: staged.0,
            stage: filed(&audience, lent, books.prior(), staged)?,
            keyed: false,
        });
    }
    put.extend(audience.written(lent));
    Ok(Answer::Ordered {
        head: Box::new(audience.head()?),
        put,
    })
}

/// docs/spec/sync/keys.yaml, Staged
fn filed(
    audience: &Audience,
    lent: &Lent,
    prior: Option<&dyn Prior>,
    (id, claims): Staged<'_>,
) -> Result<Stage, Refused> {
    let length = u32::try_from(audience.length()).unwrap_or(u32::MAX);
    let (mut stage, keyed) = lent.first(Ref::Stage(id), decode_staging).map_or_else(
        || (Stage::opened(length), false),
        |(_, stage, keyed)| (stage, keyed),
    );
    let mut here: BTreeMap<Digest, Claim> = BTreeMap::new();
    let mut taken = !keyed;
    // docs/spec/principles.yaml, Cost
    let accounts = claims
        .iter()
        .filter_map(|claim| Some((claim.account()?, claim)));
    for (account, claim) in accounts {
        let held = here
            .get(account)
            .copied()
            .or_else(|| lent.first(Ref::Claim(id, *account), Claim::decode));
        match stage.claim(audience, prior, claim, held.as_ref())? {
            Some(next) => stage = next,
            None => taken = false,
        }
        here.insert(*account, *claim);
    }
    if taken {
        Ok(stage)
    } else {
        Err(SealError::unadmitted("a claim its staging does not take").into())
    }
}

/// docs/spec/sync/keys.yaml, Anchored
fn account(entry: &[u8], at: u64, open: &[Tenure]) -> Result<Answer, Refused> {
    let entry = suite::read(entry, Entry::decode)?;
    let seated = open.iter().map(|held| held.device).collect();
    let (opened, closed) = tenures(&entry.body.op, seated);
    let closed = open
        .iter()
        .filter(|held| closed.contains(&held.device))
        .map(|held| Tenure { until: at, ..*held });
    let opened = opened.map(|device| Tenure {
        device,
        from: at,
        until: u64::MAX,
    });
    Ok(Answer::Tenures(closed.chain(opened).collect()))
}
