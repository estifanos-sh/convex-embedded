//! docs/spec/sync/keys.yaml, Paged, Staged; docs/engineering/shape.yaml, Engines

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use value::{Digest, Reader, Refusal as Unread, Writer};

pub use crate::audience::Row;
use crate::audience::{Audience, Now, Refusal, Succession, lengths};
use crate::key::KEY_ID;
use crate::layout::{Entry, Kind, Member, Name, Op, Seen};
use crate::log::{Held, History, tenures};
use crate::staging::Stage;
use crate::{Moves, SealError, suite};

#[cfg(target_family = "wasm")]
mod abi;
mod wire;
pub use wire::served;

/// docs/spec/sync/keys.yaml, Paged
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Ref {
    Fold(Row),
    Entry(Digest, u32),
    Tenure(Digest, [u8; 32], u32),
    Dismissed(Digest, u32, u32),
    Recipient(Digest, u32),
    Succeeded(u32),
    Removes(u32, u32),
    Stagings,
    Stage([u8; KEY_ID]),
    Wrapped([u8; KEY_ID], Digest),
}

/// docs/spec/sync/keys.yaml, Paged
#[derive(Default)]
pub struct Lent {
    rows: BTreeMap<Ref, Vec<Vec<u8>>>,
    asked: RefCell<BTreeSet<Ref>>,
}

impl Lent {
    fn new(lent: Vec<(Ref, Vec<Vec<u8>>)>, length: Option<u32>) -> Self {
        let mut rows: BTreeMap<Ref, Vec<Vec<u8>>> = lent.into_iter().collect();
        let ranged: Vec<(u32, Vec<u8>)> = rows
            .iter()
            .filter(|(of, _)| {
                matches!(
                    of,
                    Ref::Fold(Row::Signed(..) | Row::SignedBy(..) | Row::Under(_))
                )
            })
            .flat_map(|(_, held)| held)
            .filter_map(|bytes| Some((Reader::new(bytes).u32().ok()?, bytes.clone())))
            .collect();
        for (at, bytes) in ranged {
            rows.entry(Ref::Fold(Row::Node(at)))
                .or_insert_with(|| vec![bytes]);
        }
        // docs/spec/sync/keys.yaml, Rooted
        for at in [Some(0), length].into_iter().flatten() {
            rows.entry(Ref::Fold(Row::Node(at))).or_default();
        }
        Self {
            rows,
            asked: RefCell::default(),
        }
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

    fn all<T>(&self, of: Ref, decode: fn(&mut Reader<'_>) -> Result<T, Unread>) -> Vec<T> {
        let rows = self.rows(of).unwrap_or_default();
        rows.iter()
            .filter_map(|bytes| row(bytes, decode).ok())
            .collect()
    }

    pub(crate) fn reach(&self, of: Row) {
        self.rows(Ref::Fold(of));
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

fn name_of(input: &mut Reader<'_>) -> Result<[u8; 32], Unread> {
    input.array()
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

    fn seated_at(&self, device: &[u8; 32], length: u32) -> bool {
        let of = Ref::Tenure(self.account, *device, length);
        self.lent.rows(of).is_none_or(|rows| {
            rows.iter()
                .filter_map(|bytes| row(bytes, Tenure::decode).ok())
                .any(|held| held.from < u64::from(length) && u64::from(length) <= held.until)
        })
    }

    fn dismissed(&self, after: u32, before: u32) -> Vec<[u8; 32]> {
        let stretch = u64::from(after)..u64::from(before);
        self.lent
            .all(Ref::Dismissed(self.account, after, before), Tenure::decode)
            .into_iter()
            .filter(|held| stretch.contains(&held.until))
            .map(|held| held.device)
            .collect()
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
    succeeded: Option<(Op, Digest)>,
    lent: &'l Lent,
}

impl<'l> Books<'l> {
    fn open(lent: &'l Lent, entry: &Entry) -> Self {
        let signer = entry.body.anchor.as_ref().map(|anchor| anchor.account);
        let named = lengths(&entry.body.op)
            .into_iter()
            .map(|(account, _)| account);
        let books = signer
            .into_iter()
            .chain(named)
            .map(|account| (account, Book { account, lent }))
            .collect();
        let succeeded = entry.body.from.as_ref().and_then(|from| {
            let rows = lent.rows(Ref::Succeeded(from.length))?;
            let was = suite::read(rows.first()?, Entry::decode).ok()?;
            let digest = was.digest().ok()?;
            Some((was.body.op, digest))
        });
        Self {
            named: books,
            succeeded,
            lent,
        }
    }
}

impl Held for Books<'_> {
    fn account(&self, root: &Digest) -> Option<&dyn History> {
        self.named.get(root).map(|book| book as &dyn History)
    }

    fn reappends(&self, _from: &Seen) -> Option<(&Op, &Digest)> {
        self.succeeded.as_ref().map(|(op, digest)| (op, digest))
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
    pub count: u32,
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
        out.u32(self.count);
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
            count: input.u32()?,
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
        alive: bool,
        row: Vec<u8>,
    },
    Invite {
        entry: Digest,
        row: Vec<u8>,
    },
    Stage {
        id: [u8; KEY_ID],
        stage: Stage,
    },
}

/// docs/spec/sync/keys.yaml, Staged
#[must_use]
pub fn staging(id: &[u8; KEY_ID], stage: Stage) -> Vec<u8> {
    encoded(&mut |out| {
        out.raw(id);
        let (tag, wraps) = columns(stage);
        out.byte(tag);
        out.u32(wraps);
    })
}

/// docs/spec/sync/keys.yaml, Staged
const fn columns(stage: Stage) -> (u8, u32) {
    match stage {
        Stage::Live(wraps) => (0, wraps),
        Stage::Keyed => (1, 0),
        Stage::Superseded => (2, 0),
        Stage::Reaped => (3, 0),
        Stage::Tainted => (4, 0),
    }
}

fn decode_staging(input: &mut Reader<'_>) -> Result<([u8; KEY_ID], Stage), Unread> {
    let id = input.array()?;
    let tag = input.tag(5)?;
    let wraps = input.u32()?;
    let stage = match tag {
        0 => Stage::Live(wraps),
        1 => Stage::Keyed,
        2 => Stage::Superseded,
        3 => Stage::Reaped,
        _ => Stage::Tainted,
    };
    Ok((id, stage))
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
        entry: Vec<u8>,
        wraps: Vec<(Digest, [u8; 32])>,
    },
    File {
        head: Head,
        id: [u8; KEY_ID],
        wraps: Vec<(Digest, [u8; 32])>,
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
        out: Vec<u32>,
    },
    Filed {
        id: [u8; KEY_ID],
        stage: Stage,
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
    Tenures(Vec<Tenure>),
    Refused(Refused),
}

/// docs/spec/sync/keys.yaml, Anchored, Staged
#[derive(Debug)]
pub enum Refused {
    Behind { log: Digest, length: u32 },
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
#[must_use]
pub fn answered(call: &Call, rows: Vec<(Ref, Vec<Vec<u8>>)>) -> Answer {
    let length = match call {
        Call::Judge { head, .. } => head.as_ref().map(|head| head.length),
        _ => None,
    };
    let lent = Rc::new(Lent::new(rows, length));
    let answer = match call {
        Call::Judge { head, entry, wraps } => judged(&lent, head.as_ref(), entry, wraps),
        Call::File { head, id, wraps } => paged(&lent, head, *id, wraps),
        Call::Stands { head, account } => stands(&lent, head, account),
        Call::Live { head, invite } => Audience::lend(head, &lent)
            .map(|audience| Answer::Live(audience.invite_at(invite).is_some_and(|(_, live)| live)))
            .map_err(Refused::from),
        Call::Account { entry, at, open } => account(entry, *at, open),
    };
    let asked = lent.asks();
    if asked.is_empty() {
        answer.unwrap_or_else(Answer::Refused)
    } else {
        Answer::Asks(asked)
    }
}

fn stands(lent: &Rc<Lent>, head: &Head, account: &Digest) -> Result<Answer, Refused> {
    let audience = Audience::lend(head, lent)?;
    Ok(Answer::Stands {
        now: audience.now(account),
        sealer: audience.kind(account) == Some(Kind::Sealer),
        place: audience.place(account),
        recipient: audience.latest_recipient(account).copied(),
        left: audience.left(account),
    })
}

/// docs/spec/sync/keys.yaml, Anchored, Staged
fn judged(
    lent: &Rc<Lent>,
    head: Option<&Head>,
    entry: &[u8],
    wraps: &[(Digest, [u8; 32])],
) -> Result<Answer, Refused> {
    let entry = suite::read(entry, Entry::decode)?;
    let books = Books::open(lent, &entry);
    let mut audience = match head {
        Some(head) => Audience::lend(head, lent)?,
        None => Audience::lend_root(&entry, lent)?,
    };
    let moves = audience.judge(&entry, &books)?;
    if entry.body.from.is_some() && books.succeeded.is_none() {
        return Err(
            SealError::unadmitted("a re-append of no entry the succeeded log holds").into(),
        );
    }
    if !lent.asks().is_empty() {
        return Ok(Answer::Asks(lent.asks()));
    }
    let mut put = match &entry.body.op {
        Op::Key { id, .. } => keyed(&audience, lent, *id, wraps)?,
        _ => carried(lent, &moves),
    };
    audience.apply(moves);
    if !lent.asks().is_empty() {
        return Ok(Answer::Asks(lent.asks()));
    }
    let (written, out) = audience.written(lent);
    put.extend(written);
    Ok(Answer::Ordered {
        head: Box::new(audience.head()?),
        put,
        out,
    })
}

/// docs/spec/sync/keys.yaml, Staged
fn carried(lent: &Lent, moves: &Moves) -> Vec<Put> {
    lent.all(Ref::Stagings, decode_staging)
        .into_iter()
        .filter_map(|(id, was)| {
            let stage = was.carry(moves, &|account| {
                lent.first(Ref::Wrapped(id, *account), name_of)
            });
            (stage != was).then_some(Put::Stage { id, stage })
        })
        .collect()
}

/// docs/spec/sync/keys.yaml, Staged
fn keyed(
    audience: &Audience,
    lent: &Lent,
    id: [u8; KEY_ID],
    wraps: &[(Digest, [u8; 32])],
) -> Result<Vec<Put>, Refused> {
    let stage = filed(audience, lent, id, wraps)?;
    if !stage.keys(audience) {
        return Err(Refused::Unstaged);
    }
    let reaped = lent
        .all(Ref::Stagings, decode_staging)
        .into_iter()
        .filter(|(other, _)| *other != id)
        .map(|(other, _)| Put::Stage {
            id: other,
            stage: Stage::Reaped,
        });
    Ok(std::iter::once(Put::Stage {
        id,
        stage: Stage::Keyed,
    })
    .chain(reaped)
    .collect())
}

/// docs/spec/sync/keys.yaml, Staged
fn filed(
    audience: &Audience,
    lent: &Lent,
    id: [u8; KEY_ID],
    wraps: &[(Digest, [u8; 32])],
) -> Result<Stage, Refused> {
    let mut stage = lent
        .first(Ref::Stage(id), decode_staging)
        .map_or(Stage::Live(0), |(_, stage)| stage);
    let mut here: BTreeMap<Digest, [u8; 32]> = BTreeMap::new();
    let mut taken = true;
    // docs/spec/principles.yaml, Cost
    for (account, recipient) in wraps {
        let held = here
            .get(account)
            .copied()
            .or_else(|| lent.first(Ref::Wrapped(id, *account), name_of));
        match stage.file(audience, (account, recipient), held.as_ref()) {
            Some(next) => stage = next,
            None => taken = false,
        }
        here.insert(*account, *recipient);
    }
    if taken {
        Ok(stage)
    } else {
        Err(SealError::unadmitted("a staged wrap its staging does not take").into())
    }
}

/// docs/spec/sync/keys.yaml, Staged
fn paged(
    lent: &Rc<Lent>,
    head: &Head,
    id: [u8; KEY_ID],
    wraps: &[(Digest, [u8; 32])],
) -> Result<Answer, Refused> {
    let audience = Audience::lend(head, lent)?;
    if audience.spent(&id) {
        return Err(SealError::unadmitted("a staging of a generation the log holds").into());
    }
    let stage = filed(&audience, lent, id, wraps)?;
    Ok(Answer::Filed { id, stage })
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
