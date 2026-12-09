//! A session's state in the store (docs/spec/sync/peers.yaml, Effects), each in the identity's
//! partition:
//!
//! - clock: `[Session][identity]` → the member's index while a session is open, and the store's
//!   clock, the greatest stamp it has given, placed or absorbed, kept whether or not one is open
//!   (docs/spec/sync/peers.yaml, Stamp), the commit timestamp that registered the store
//!   (docs/spec/fields/conflicts.yaml, Front) and the first own frame whose stamp waits on its
//!   gate; and `[Session][identity][writer]` → the member whose
//!   frames carry that field writer's rows;
//! - frames: `[SessionFrames][identity][author][draw][counter]` → flags (the member knows the author's
//!   chain through the frame (Chain), a verdict named the record rejected (Released), the record
//!   holds the author's signature, the frame is the member's own call's, and the record holds its
//!   author's signature of the verdict that named it rejected), the frame, encoded, for the
//!   member's own call its mutation id, so a send that finds the frame alone still writes the
//!   call's framed record (docs/spec/storage/outbox.md, Framed), then the chain (8 bytes) where
//!   known, the signature (64 bytes) where held and the verdict's (64 bytes) where held, last so a
//!   frame neither pays for them: an
//!   author's last key is its entry in the member's vector (Link), so no vector is kept beside
//!   them;
//! - cells: `[SessionCells][identity][table][row][field]` → the key of the write a field shows and
//!   what the field held before the session's first write to it; the field `""` is the row's own
//!   cell, a session's insert or delete of it, a deleted row's naming every delete placed of it;
//! - waits: `[SessionFields][identity][table][row][field][wait][author][draw][counter]` → nothing: a
//!   frame's field row its member cannot file yet, under what it waits on, the field's landing or
//!   one dot its frontier names (`[1][writer][counter]`), so the arrival of that dot wakes it alone;
//!   and `[SessionFields][identity][table][row][field][2][writer][counter]` → nothing: another
//!   writer's row held pending whose record a verdict named rejected, asked of the deployment's
//!   log until the member answers it (docs/spec/fields/log.yaml, Spent);
//! - unfiled: `[SessionUnfiled][identity][table][row]` → nothing: a row another member inserted
//!   that this member placed and no pair files yet, so the rows a resolve names are read alone
//!   (docs/spec/sync/pages.yaml, Echo);
//! - unasked: `[SessionUnasked][identity][table][row][field][writer][counter]` → nothing: another
//!   writer's row filed pending since the last ask, asked of the log at the next link's open or
//!   author's leaving the link set, so an ask costs the rows placed since the one before
//!   (Principle 7).
//! - rows: `[SessionRows][identity][table][row][author][draw][counter]` → nothing: a frame whose
//!   writes to the row wait to place, on a field row it cannot file yet or on its author's
//!   earlier frame on the row still waiting, so a frame looks up only the one before it
//!   (docs/spec/sync/peers.yaml, Placed);
//! - landed: `[SessionLanded][identity][field]` → nothing: a held field whose chunks landed in a
//!   query set at or past the store's registration, so its gate stays open across a close and a
//!   reopen (docs/spec/fields/conflicts.yaml, Front).

use value::{Reader, Value, Writer};

use super::Keys;
use super::documents::read_id;
use super::fields::{FieldPlace, Place};
use super::key::Key;
use super::names::Kind;
use super::record::{Record, Values};
use super::table::Table;
use crate::error::StorageError;
use crate::push::Frame;
use crate::store::Decided;

/// The field a row's own cell is filed under: no Convex field is named by the empty string.
pub(crate) const ROW: &str = "";

/// docs/spec/sync/peers.yaml, Stamp: the stamp an own frame holds while it waits on its gate,
/// above every stamp a member draws (each at most `SAFE`) and outside the stamps a push states,
/// so its rows and held records rank where the stamp its first send gives them ranks.
pub(crate) const WAITING: u64 = u64::MAX;

/// docs/spec/sync/peers.yaml, Link: a frame's place among its author's: its draw, the fresh
/// writers its store drew after a cut before it, then its number in that draw. A frame goes out
/// only once its draw is fenced, so a cut takes back no draw a frame went under and a fresh
/// writer's frames never meet a lost one's (docs/spec/sync/reclaim.yaml, Peered;
/// `lean/Embedded/Cut.lean`, `writer_unequivocal`); a later draw's frames follow an earlier one's,
/// so an author's frames keep one order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Turn {
    pub draw: u64,
    pub counter: u64,
}

impl Turn {
    /// Past every turn.
    pub const MAX: Self = Self::new(u64::MAX, u64::MAX);

    #[must_use]
    pub const fn new(draw: u64, counter: u64) -> Self {
        Self { draw, counter }
    }

    /// docs/spec/sync/peers.yaml, Link: whether a frame at this turn comes next after one at
    /// `last` (the default for none), the next number in its draw or a later draw's first.
    #[must_use]
    pub const fn follows(self, last: Self) -> bool {
        (self.draw == last.draw && self.counter == last.counter.saturating_add(1))
            || (self.draw > last.draw && self.counter == 1)
    }

    /// The turn before it in its draw, none for the draw's first number.
    #[must_use]
    pub fn before(self) -> Option<Self> {
        self.counter
            .checked_sub(1)
            .filter(|counter| *counter > 0)
            .map(|counter| Self::new(self.draw, counter))
    }

    /// The turn after it in its draw.
    #[must_use]
    pub const fn after(self) -> Self {
        Self::new(self.draw, self.counter.saturating_add(1))
    }
}

impl Frame {
    /// docs/spec/sync/peers.yaml, Link: the frame's place among its author's.
    #[must_use]
    pub const fn turn(&self) -> Turn {
        Turn::new(self.draw, self.counter)
    }
}

/// docs/spec/sync/peers.yaml, Placed: `(stamp, author, turn)`, the order every member places
/// by. A record queued orders at its queuing commit's stamp, above every stamp the member had
/// placed, and one whose frame waits on its gate at [`WAITING`] until its first send gives it its
/// stamp, above every stamp the member placed by then (Stamp).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Rank {
    pub stamp: u64,
    pub author: u32,
    pub turn: Turn,
}

impl Rank {
    /// The index a member frames its records under before the directory names its own, which
    /// the directory never assigns (docs/spec/sync/peers.yaml, Members).
    pub const UNASSIGNED: u32 = 0;
}

/// docs/spec/sync/peers.yaml, Chain: an author's running digest through one of its frames.
pub type Chain = [u8; 8];

/// What an author's chain stood at before one of its frames, as its sender knows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prior {
    /// The frame is the first of its author's session.
    First,
    /// The author's chain through the frame before it.
    After(Chain),
}

impl Prior {
    /// The author's chain through `frame`, encoded, from this prior.
    #[must_use]
    pub fn chain(self, frame: &[u8]) -> Chain {
        let mut hasher = value::Hasher::new(value::Domain::SESSION_CHAIN);
        if let Self::After(chain) = self {
            hasher.fixed(&chain);
        }
        hasher.bytes(frame);
        let digest = hasher.finish();
        let mut chain = [0; 8];
        chain.copy_from_slice(&digest[..8]);
        chain
    }
}

/// An open session's head.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Head {
    pub(crate) me: u32,
    pub(crate) stamp: u64,
}

/// The store's clock in a partition, and the member while a session is open.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Clock {
    pub(crate) member: Member,
    pub(crate) stamp: u64,
    /// docs/spec/fields/conflicts.yaml, Front: the commit timestamp at or before which the
    /// deployment registered the store under the partition's principal, the first a push answer
    /// that settled a record of it named.
    pub(crate) registered: Option<u64>,
}

/// docs/spec/sync/peers.yaml, Closed
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Member {
    #[default]
    Closed,
    Open {
        me: u32,
        /// docs/spec/sync/peers.yaml, Stamp: the member's first own frame that waits on its gate;
        /// it and every own frame after it hold [`WAITING`] until a send stamps them, in turn
        /// order.
        unstamped: Option<Turn>,
    },
}

impl Clock {
    pub(crate) const fn me(&self) -> Option<u32> {
        match self.member {
            Member::Open { me, .. } => Some(me),
            Member::Closed => None,
        }
    }

    pub(crate) const fn unstamped(&self) -> Option<Turn> {
        match self.member {
            Member::Open { unstamped, .. } => unstamped,
            Member::Closed => None,
        }
    }

    pub(crate) const fn head(self) -> Option<Head> {
        match self.member {
            Member::Open { me, .. } => Some(Head {
                me,
                stamp: self.stamp,
            }),
            Member::Closed => None,
        }
    }
}

/// What a cell's write did to its row, for the row's own cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Did {
    Wrote = 0,
    Inserted = 1,
    Deleted = 2,
    /// The row another member inserted is filed under the deployment's answer, which landed
    /// before its author's verdict (docs/spec/sync/peers.yaml, Placed): its author's later
    /// writes to the id it minted place nothing, the answer carrying them.
    Adopted = 3,
}

/// What a retraction puts back for a cell: what its field, or for the row's own cell its row,
/// held before the session first wrote it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Base {
    /// The field's value, or the row's plain fields with the cell's creation time.
    Held(Value),
    /// The field held nothing on a row the member held, or the row did not exist.
    Absent,
    /// The session inserted the row: the field holds what its insert wrote.
    Inserted,
}

/// The write a field shows and what it held before the session first wrote it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Cell {
    pub(crate) order: Rank,
    pub(crate) did: Did,
    pub(crate) base: Base,
    pub(crate) created: f64,
    /// A deleted row's other deletes, in rank order: a retraction of the one `order` names
    /// leaves the row deleted by the next.
    pub(crate) deletes: Vec<Rank>,
}

impl Cell {
    /// The cell a deleted row keeps of the deletes `keep` admits, the one it names first where
    /// that is kept; none when it admits none.
    pub(crate) fn kept(&self, keep: &dyn Fn(&Rank) -> bool) -> Option<Self> {
        let mut ranks = std::iter::once(self.order)
            .chain(self.deletes.iter().copied())
            .filter(|rank| keep(rank));
        let order = ranks.next()?;
        Some(Self {
            order,
            did: self.did,
            base: self.base.clone(),
            created: self.created,
            deletes: ranks.collect(),
        })
    }

    fn encode(&self) -> Vec<u8> {
        let record = Record::default()
            .int(self.order.stamp.cast_signed())
            .int(i64::from(self.order.author))
            .int(self.order.turn.draw.cast_signed())
            .int(self.order.turn.counter.cast_signed())
            .int(self.did as i64)
            .int(match self.base {
                Base::Absent => 0,
                Base::Inserted => 1,
                Base::Held(_) => 2,
            })
            .opt_value(match &self.base {
                Base::Held(value) => Some(value),
                Base::Absent | Base::Inserted => None,
            })
            .int(self.created.to_bits().cast_signed())
            .int(i64::try_from(self.deletes.len()).unwrap_or(i64::MAX));
        self.deletes
            .iter()
            .fold(record, |record, rank| {
                record
                    .int(rank.stamp.cast_signed())
                    .int(i64::from(rank.author))
                    .int(rank.turn.draw.cast_signed())
                    .int(rank.turn.counter.cast_signed())
            })
            .into_bytes()
    }

    fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        let stamp = values.int()?.cast_unsigned();
        let author = u32::try_from(values.int()?).map_err(|_| corrupt("an author"))?;
        let turn = Turn::new(values.int()?.cast_unsigned(), values.int()?.cast_unsigned());
        let did = match values.int()? {
            0 => Did::Wrote,
            1 => Did::Inserted,
            2 => Did::Deleted,
            3 => Did::Adopted,
            _ => return Err(corrupt("a cell's write")),
        };
        let base = match (values.int()?, values.opt_value()?) {
            (0, None) => Base::Absent,
            (1, None) => Base::Inserted,
            (2, Some(value)) => Base::Held(value),
            _ => return Err(corrupt("a cell's base")),
        };
        let created = f64::from_bits(values.int()?.cast_unsigned());
        let count = usize::try_from(values.int()?).map_err(|_| corrupt("a cell's deletes"))?;
        let mut deletes = Vec::with_capacity(count.min(values.remaining()));
        for _ in 0..count {
            deletes.push(Rank {
                stamp: values.int()?.cast_unsigned(),
                author: u32::try_from(values.int()?).map_err(|_| corrupt("an author"))?,
                turn: Turn::new(values.int()?.cast_unsigned(), values.int()?.cast_unsigned()),
            });
        }
        values.end()?;
        Ok(Self {
            order: Rank {
                stamp,
                author,
                turn,
            },
            did,
            base,
            created,
            deletes,
        })
    }
}

/// What a frame's field row waits on before its member files it (docs/spec/sync/peers.yaml,
/// Placed): the field's landing, or a dot its frontier names that the member does not know.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Wait {
    Unlanded,
    Dot(sequence::Writer, u64),
}

/// A frame's signature by its author's device key (docs/spec/sync/peers.yaml, Signed).
pub type Signature = [u8; 64];

/// A frame record's first byte: the author's chain through it is known.
const KNOWN: u8 = 1;
/// A frame record's first byte: a verdict named the record rejected (docs/spec/sync/peers.yaml,
/// Released).
const REJECTED: u8 = 2;
/// A frame record's first byte: the record holds its author's signature of the frame.
const SIGNED: u8 = 4;
/// A frame record's first byte: the frame's mutation id follows it.
const CALLED: u8 = 8;
/// A frame record's first byte: the record holds its author's signature of the verdict that named
/// it rejected (docs/spec/sync/peers.yaml, Released), after the frame's.
const VOUCHED: u8 = 16;
/// The bytes a frame record's chain and signatures take at its end, by its flags.
const fn trailing(flags: u8) -> usize {
    (if flags & KNOWN == 0 { 0 } else { 8 })
        + (if flags & SIGNED == 0 { 0 } else { 64 })
        + if flags & VOUCHED == 0 { 0 } else { 64 }
}

/// A frame record's flags, and its bytes past them less the chain and signatures at its end.
fn opened(bytes: &[u8]) -> Result<(u8, &[u8]), StorageError> {
    let (&flags, rest) = bytes.split_first().ok_or_else(|| corrupt("a chain"))?;
    if flags & !(KNOWN | REJECTED | SIGNED | CALLED | VOUCHED) != 0 {
        return Err(corrupt("a chain"));
    }
    let body = rest
        .len()
        .checked_sub(trailing(flags))
        .ok_or_else(|| corrupt("a chain"))?;
    Ok((flags, &rest[..body]))
}

fn chained(bytes: &[u8]) -> Result<(Frame, Option<Chain>), StorageError> {
    let (flags, body) = opened(bytes)?;
    let frame = Frame::decode(&mut Reader::new(body)).map_err(|_| corrupt("a frame"))?;
    let chain = match bytes.get(1 + body.len()..9 + body.len()) {
        Some(chain) if flags & KNOWN != 0 => {
            Some(chain.try_into().map_err(|_| corrupt("a chain"))?)
        }
        _ => None,
    };
    Ok((frame, chain))
}

fn called(bytes: &[u8]) -> Result<Option<String>, StorageError> {
    let (flags, body) = opened(bytes)?;
    if flags & CALLED == 0 {
        return Ok(None);
    }
    let mut input = Reader::new(body);
    Frame::decode(&mut input).map_err(|_| corrupt("a frame"))?;
    input.str().map(Some).map_err(|_| corrupt("a frame's call"))
}

fn signed(bytes: &[u8]) -> Result<Option<Signature>, StorageError> {
    let (flags, body) = opened(bytes)?;
    if flags & SIGNED == 0 {
        return Ok(None);
    }
    let at = 1 + body.len() + if flags & KNOWN == 0 { 0 } else { 8 };
    Ok(Some(
        bytes
            .get(at..at + 64)
            .and_then(|signature| signature.try_into().ok())
            .ok_or_else(|| corrupt("a signature"))?,
    ))
}

/// Whether a verdict named the record rejected, with its author's signature of that verdict where
/// the record holds it.
fn rejection(bytes: &[u8]) -> Result<Option<Decided>, StorageError> {
    let (flags, _) = opened(bytes)?;
    if flags & REJECTED == 0 {
        return Ok(None);
    }
    if flags & VOUCHED == 0 {
        return Ok(Some(Decided::Rejected(None)));
    }
    let at = bytes.len() - 64;
    Ok(Some(Decided::Rejected(Some(
        bytes
            .get(at..)
            .and_then(|signature| signature.try_into().ok())
            .ok_or_else(|| corrupt("a verdict's signature"))?,
    ))))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn corrupt(what: &str) -> StorageError {
    StorageError::IncompatibleStore(format!("a session record holds {what} it cannot read"))
}

impl Keys<'_> {
    pub(crate) fn session_clock(&self, identity: &str) -> Result<Clock, StorageError> {
        let mut found = Ok(Clock::default());
        let key = self.scoped(Table::Session, identity)?;
        self.read_with(key, &mut |bytes| {
            found = (|| {
                let mut values = Values::new(bytes);
                let me = values
                    .opt_int()?
                    .map(|me| u32::try_from(me).map_err(|_| corrupt("a member index")))
                    .transpose()?;
                let stamp = values.int()?.cast_unsigned();
                let registered = values.opt_int()?.map(i64::cast_unsigned);
                let unstamped = match values.opt_int()? {
                    Some(draw) => Some(Turn::new(
                        draw.cast_unsigned(),
                        values.int()?.cast_unsigned(),
                    )),
                    None => None,
                };
                values.end()?;
                let member = match (me, unstamped) {
                    (Some(me), unstamped) => Member::Open { me, unstamped },
                    (None, None) => Member::Closed,
                    (None, Some(_)) => return Err(corrupt("a wait with no member")),
                };
                Ok(Clock {
                    member,
                    stamp,
                    registered,
                })
            })();
        })?;
        found
    }

    pub(crate) fn session_clock_write(
        &mut self,
        identity: &str,
        clock: Clock,
    ) -> Result<(), StorageError> {
        let key = self.scoped(Table::Session, identity)?.into_bytes();
        let record = Record::default()
            .opt_int(clock.me().map(i64::from))
            .int(clock.stamp.cast_signed())
            .opt_int(clock.registered.map(u64::cast_signed))
            .opt_int(clock.unstamped().map(|turn| turn.draw.cast_signed()));
        let record = match clock.unstamped() {
            Some(turn) => record.int(turn.counter.cast_signed()),
            None => record,
        };
        self.write(key, record.into_bytes());
        Ok(())
    }

    /// Names `author` as the member whose frames carry `writer`'s field rows, its row `counter`
    /// in the frame `base + counter` of draw `draw` (docs/spec/sync/peers.yaml, Stamp).
    pub(crate) fn session_author_write(
        &mut self,
        identity: &str,
        writer: &sequence::Writer,
        (author, draw, base): (u32, u64, u64),
    ) -> Result<(), StorageError> {
        let key = self
            .scoped(Table::Session, identity)?
            .fixed(&writer.0)
            .into_bytes();
        let base = i64::try_from(base).map_err(|_| corrupt("a frame base"))?;
        self.write(
            key,
            Record::default()
                .int(i64::from(author))
                .int(draw.cast_signed())
                .int(base)
                .into_bytes(),
        );
        Ok(())
    }

    /// The member whose frames carry `writer`'s field rows, where this member placed one, the
    /// draw its frames go under and the frames its author's earlier writers of that draw took.
    pub(crate) fn session_author(
        &self,
        identity: &str,
        writer: &sequence::Writer,
    ) -> Result<Option<(u32, u64, u64)>, StorageError> {
        let mut found = Ok(None);
        let key = self.scoped(Table::Session, identity)?.fixed(&writer.0);
        self.read_with(key, &mut |bytes| {
            found = (|| {
                let mut values = Values::new(bytes);
                let author = u32::try_from(values.int()?).map_err(|_| corrupt("an author"))?;
                let draw = values.int()?.cast_unsigned();
                let base = u64::try_from(values.int()?).map_err(|_| corrupt("a frame base"))?;
                values.end()?;
                Ok(Some((author, draw, base)))
            })();
        })?;
        found
    }

    /// The last turn of `author`'s frames this member holds, the default for none.
    pub(crate) fn session_heard(&self, identity: &str, author: u32) -> Result<Turn, StorageError> {
        let prefix = self
            .scoped(Table::SessionFrames, identity)?
            .ordinal(u64::from(author));
        let mut last = Turn::default();
        self.range(prefix, None, lsm::Order::Desc, 1, &mut |mut fields, _| {
            last = Turn::new(fields.ordinal()?, fields.ordinal()?);
            Ok(false)
        })?;
        Ok(last)
    }

    /// Every author whose frames the member holds, with its last turn, in author order: one
    /// seek to each author's first frame and one to its last.
    pub(crate) fn session_vector(&self, identity: &str) -> Result<Vec<(u32, Turn)>, StorageError> {
        let prefix = self.scoped(Table::SessionFrames, identity)?;
        let mut out = Vec::new();
        let mut next = Some(0_u64);
        while let Some(floor) = next {
            let lower = prefix.clone().ordinal(floor).into_bytes();
            let mut found = None;
            self.range_from(
                prefix.clone(),
                &lower,
                None,
                lsm::Order::Asc,
                1,
                lsm::Admit::Cache,
                &mut |mut fields, _| {
                    found = Some(fields.ordinal()?);
                    Ok(false)
                },
            )?;
            let Some(author) = found else {
                break;
            };
            let author = u32::try_from(author).map_err(|_| corrupt("an author"))?;
            out.push((author, self.session_heard(identity, author)?));
            next = u64::from(author).checked_add(1);
        }
        Ok(out)
    }

    fn frame_key(&self, identity: &str, author: u32, turn: Turn) -> Result<Key, StorageError> {
        Ok(self
            .scoped(Table::SessionFrames, identity)?
            .ordinal(u64::from(author))
            .ordinal(turn.draw)
            .ordinal(turn.counter))
    }

    pub(crate) fn session_frame(
        &self,
        identity: &str,
        author: u32,
        counter: Turn,
    ) -> Result<Option<Frame>, StorageError> {
        Ok(self
            .session_chained(identity, author, counter)?
            .map(|(frame, _)| frame))
    }

    /// `author`'s frame `counter` as this member holds it, with the author's chain through it
    /// where the member knows it.
    pub(crate) fn session_chained(
        &self,
        identity: &str,
        author: u32,
        counter: Turn,
    ) -> Result<Option<(Frame, Option<Chain>)>, StorageError> {
        let mut found = Ok(None);
        self.read_with(self.frame_key(identity, author, counter)?, &mut |bytes| {
            found = chained(bytes).map(Some);
        })?;
        found
    }

    /// `author`'s frames this member holds past `after`, in turn order, each with the
    /// author's chain through it where known: one scan.
    pub(crate) fn session_frames(
        &self,
        identity: &str,
        author: u32,
        after: Turn,
    ) -> Result<Vec<(Frame, Option<Chain>)>, StorageError> {
        let prefix = self
            .scoped(Table::SessionFrames, identity)?
            .ordinal(u64::from(author));
        let past = prefix
            .clone()
            .ordinal(after.draw)
            .ordinal(after.counter)
            .into_bytes();
        let mut out = Vec::new();
        self.range(
            prefix,
            Some(&past),
            lsm::Order::Asc,
            usize::MAX,
            &mut |_, bytes| {
                out.push(chained(bytes)?);
                Ok(true)
            },
        )?;
        Ok(out)
    }

    /// Writes `frame` under its author and counter with the author's chain through it, from
    /// `prior` where the member knows it, the author's signature, which `sign` gives from the
    /// frame's bytes, and the mutation id of the member's own `call` it frames; answers the
    /// frame's encoding's length and the chain.
    pub(crate) fn session_frame_write(
        &mut self,
        identity: &str,
        frame: &Frame,
        call: Option<&str>,
        prior: Option<Prior>,
        sign: &mut dyn FnMut(&[u8]) -> Option<Signature>,
    ) -> Result<(usize, Option<Chain>), StorageError> {
        let key = self
            .frame_key(identity, frame.author, frame.turn())?
            .into_bytes();
        let mut measured = Writer::measure();
        frame.encode(&mut measured);
        let length = measured.size();
        if let Some(call) = call {
            measured.str(call);
        }
        let room = 1 + measured.size() + trailing(KNOWN | SIGNED);
        let mut out = Writer::with_capacity(room);
        out.byte(if call.is_some() { CALLED } else { 0 });
        frame.encode(&mut out);
        if let Some(call) = call {
            out.str(call);
        }
        let mut bytes = out.finish();
        let framed = bytes.get(1..=length).unwrap_or_default();
        let chain = prior.map(|prior| prior.chain(framed));
        let signature = sign(framed);
        let mut flags = 0;
        if let Some(chain) = chain {
            flags |= KNOWN;
            bytes.extend_from_slice(&chain);
        }
        if let Some(signature) = signature {
            flags |= SIGNED;
            bytes.extend_from_slice(&signature);
        }
        if let Some(head) = bytes.first_mut() {
            *head |= flags;
        }
        self.write(key, bytes);
        Ok((length, chain))
    }

    /// The mutation id of the member's own call its frame `counter` frames: one point read.
    pub(crate) fn session_call(
        &self,
        identity: &str,
        author: u32,
        counter: Turn,
    ) -> Result<Option<String>, StorageError> {
        let mut found = Ok(None);
        self.read_with(self.frame_key(identity, author, counter)?, &mut |bytes| {
            found = called(bytes);
        })?;
        found
    }

    /// The author's signature of its frame `counter`, where this member holds the frame signed:
    /// one point read.
    pub(crate) fn session_signature(
        &self,
        identity: &str,
        author: u32,
        counter: Turn,
    ) -> Result<Option<Signature>, StorageError> {
        let mut found = Ok(None);
        self.read_with(self.frame_key(identity, author, counter)?, &mut |bytes| {
            found = signed(bytes);
        })?;
        found
    }

    /// Marks `author`'s frame `counter` rejected, with its author's signature of the verdict
    /// where `vouch` gives it, which a record marked before without one takes too; nothing where
    /// the member holds no such frame.
    pub(crate) fn session_reject(
        &mut self,
        identity: &str,
        author: u32,
        counter: Turn,
        vouch: Option<&Signature>,
    ) -> Result<(), StorageError> {
        let Some(mut bytes) = self.read(self.frame_key(identity, author, counter)?)? else {
            return Ok(());
        };
        let Some(flags) = bytes.first_mut() else {
            return Err(corrupt("a chain"));
        };
        let vouch = vouch.filter(|_| *flags & VOUCHED == 0);
        if *flags & REJECTED != 0 && vouch.is_none() {
            return Ok(());
        }
        *flags |= REJECTED;
        if let Some(vouch) = vouch {
            *flags |= VOUCHED;
            bytes.extend_from_slice(vouch);
        }
        let key = self.frame_key(identity, author, counter)?.into_bytes();
        self.write(key, bytes);
        Ok(())
    }

    /// Whether a verdict named `author`'s record `counter` rejected here, and its author's
    /// signature of the verdict where the record holds it: one point read.
    pub(crate) fn session_rejected(
        &self,
        identity: &str,
        author: u32,
        counter: Turn,
    ) -> Result<Option<Decided>, StorageError> {
        let mut found = Ok(None);
        self.read_with(self.frame_key(identity, author, counter)?, &mut |bytes| {
            found = rejection(bytes);
        })?;
        found
    }

    fn cell_key(
        &self,
        identity: &str,
        table: &str,
        row: &str,
        field: &str,
    ) -> Result<Key, StorageError> {
        Ok(self
            .rowed(Table::SessionCells, identity, table, row)?
            .text(field))
    }

    pub(crate) fn session_cell(
        &self,
        identity: &str,
        table: &str,
        row: &str,
        field: &str,
    ) -> Result<Option<Cell>, StorageError> {
        let mut found = Ok(None);
        self.read_with(self.cell_key(identity, table, row, field)?, &mut |bytes| {
            found = Cell::decode(bytes).map(Some);
        })?;
        found
    }

    pub(crate) fn session_cell_write(
        &mut self,
        identity: &str,
        table: &str,
        row: &str,
        field: &str,
        cell: &Cell,
    ) -> Result<(), StorageError> {
        let key = self.cell_key(identity, table, row, field)?.into_bytes();
        self.write(key, cell.encode());
        if field == ROW {
            let foreign = cell.did == Did::Inserted
                && self
                    .session_clock(identity)?
                    .me()
                    .is_some_and(|me| me != cell.order.author);
            if foreign {
                self.session_unfiled_write(identity, table, row)?;
            }
        }
        Ok(())
    }

    /// The row cell, of `(did, author)`, goes: a foreign insert leaves the unfiled index with it, and no
    /// other cell touches the index.
    pub(crate) fn session_unfiled_release(
        &mut self,
        identity: &str,
        table: &str,
        row: &str,
        (did, author): (Did, u32),
    ) -> Result<(), StorageError> {
        let foreign = did == Did::Inserted
            && self
                .session_clock(identity)?
                .me()
                .is_some_and(|me| me != author);
        if foreign {
            self.session_unfiled_delete(identity, table, row)?;
        }
        Ok(())
    }

    pub(crate) fn session_frame_delete(
        &mut self,
        identity: &str,
        author: u32,
        counter: Turn,
    ) -> Result<(), StorageError> {
        let key = self.frame_key(identity, author, counter)?.into_bytes();
        self.delete(key);
        Ok(())
    }

    pub(crate) fn session_cell_delete(
        &mut self,
        identity: &str,
        table: &str,
        row: &str,
        field: &str,
    ) -> Result<(), StorageError> {
        let key = self.cell_key(identity, table, row, field)?.into_bytes();
        self.delete(key);
        Ok(())
    }

    /// The cells of one row, by field, its own cell first.
    pub(crate) fn session_row_cells(
        &self,
        identity: &str,
        table: &str,
        row: &str,
    ) -> Result<Vec<(String, Cell)>, StorageError> {
        let prefix = self.rowed(Table::SessionCells, identity, table, row)?;
        let mut out = Vec::new();
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, bytes| {
                out.push((fields.text()?, Cell::decode(bytes)?));
                Ok(true)
            },
        )?;
        Ok(out)
    }

    /// Every cell of the partition, by table and row and then field.
    /// The rows of `table` another member inserted that this member placed and no pair files yet.
    pub(crate) fn session_unfiled_rows(
        &self,
        identity: &str,
        table: &str,
    ) -> Result<Vec<String>, StorageError> {
        let prefix = self.tabled(Table::SessionUnfiled, identity, table)?;
        let mut out = Vec::new();
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut key, _| {
                out.push(read_id(&mut key, table)?);
                Ok(true)
            },
        )?;
        Ok(out)
    }

    fn unfiled_key(&self, identity: &str, table: &str, row: &str) -> Result<Vec<u8>, StorageError> {
        Ok(self
            .rowed(Table::SessionUnfiled, identity, table, row)?
            .into_bytes())
    }

    pub(crate) fn session_unfiled_write(
        &mut self,
        identity: &str,
        table: &str,
        row: &str,
    ) -> Result<(), StorageError> {
        let key = self.unfiled_key(identity, table, row)?;
        self.write(key, Vec::new());
        Ok(())
    }

    pub(crate) fn session_unfiled_delete(
        &mut self,
        identity: &str,
        table: &str,
        row: &str,
    ) -> Result<(), StorageError> {
        let key = self.unfiled_key(identity, table, row)?;
        self.delete(key);
        Ok(())
    }

    pub(crate) fn session_cells(
        &self,
        identity: &str,
    ) -> Result<Vec<(String, String, String, Cell)>, StorageError> {
        let prefix = self.scoped(Table::SessionCells, identity)?;
        let keys = self;
        let mut out = Vec::new();
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, bytes| {
                let (table, row) = keys.row_of(&mut fields)?;
                out.push((table, row, fields.text()?, Cell::decode(bytes)?));
                Ok(true)
            },
        )?;
        Ok(out)
    }

    fn wait_key(&self, place: Place<'_>, wait: Wait) -> Result<Key, StorageError> {
        let key = self.place(Table::SessionFields, place)?;
        Ok(match wait {
            Wait::Unlanded => key.fixed(&[0]),
            Wait::Dot(writer, counter) => key
                .fixed(&[1])
                .fixed(&writer.0)
                .fixed(&counter.to_be_bytes()),
        })
    }

    /// Files author's frame `counter` as waiting in `place` on `wait`.
    pub(crate) fn session_wait_write(
        &mut self,
        place: Place<'_>,
        wait: Wait,
        author: u32,
        turn: Turn,
    ) -> Result<(), StorageError> {
        let key = self
            .wait_key(place, wait)?
            .ordinal(u64::from(author))
            .ordinal(turn.draw)
            .ordinal(turn.counter)
            .into_bytes();
        self.write(key, Vec::new());
        Ok(())
    }

    /// Takes the frames waiting in `place` on its landing, or on a dot of `writer` at or below
    /// `known`: one seek, and one step for each frame it wakes.
    pub(crate) fn session_wake(
        &mut self,
        place: Place<'_>,
        woken: Option<(sequence::Writer, u64)>,
    ) -> Result<Vec<(u32, Turn)>, StorageError> {
        let prefix = match woken {
            None => self.wait_key(place, Wait::Unlanded)?,
            Some((writer, _)) => self
                .place(Table::SessionFields, place)?
                .fixed(&[1])
                .fixed(&writer.0),
        };
        let known = woken.map(|(_, known)| known);
        let mut taken = Vec::new();
        self.range(
            &prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                let waited = match known {
                    None => None,
                    Some(known) => {
                        let at = fields
                            .fixed(8)?
                            .as_array::<8>()
                            .copied()
                            .map(u64::from_be_bytes)
                            .ok_or_else(|| corrupt("a wait"))?;
                        if at > known {
                            return Ok(false);
                        }
                        Some(at)
                    }
                };
                let author = u32::try_from(fields.ordinal()?).map_err(|_| corrupt("an author"))?;
                taken.push((
                    waited,
                    author,
                    Turn::new(fields.ordinal()?, fields.ordinal()?),
                ));
                Ok(true)
            },
        )?;
        let mut frames = Vec::with_capacity(taken.len());
        for (waited, author, turn) in taken {
            let key = match waited {
                None => prefix.clone(),
                Some(at) => prefix.clone().fixed(&at.to_be_bytes()),
            };
            self.delete(
                key.ordinal(u64::from(author))
                    .ordinal(turn.draw)
                    .ordinal(turn.counter)
                    .into_bytes(),
            );
            frames.push((author, turn));
        }
        Ok(frames)
    }

    fn row_key(
        &self,
        identity: &str,
        author: u32,
        (table, row): (&str, &str),
    ) -> Result<Key, StorageError> {
        Ok(self
            .rowed(Table::SessionRows, identity, table, row)?
            .ordinal(u64::from(author)))
    }

    /// Files `author`'s frame `turn` as waiting to place on the row (docs/spec/sync/peers.yaml,
    /// Placed).
    pub(crate) fn session_row_wait_write(
        &mut self,
        identity: &str,
        author: u32,
        row: (&str, &str),
        turn: Turn,
    ) -> Result<(), StorageError> {
        let key = self
            .row_key(identity, author, row)?
            .ordinal(turn.draw)
            .ordinal(turn.counter)
            .into_bytes();
        self.write(key, Vec::new());
        Ok(())
    }

    pub(crate) fn session_row_wait_delete(
        &mut self,
        identity: &str,
        author: u32,
        row: (&str, &str),
        turn: Turn,
    ) -> Result<(), StorageError> {
        let key = self
            .row_key(identity, author, row)?
            .ordinal(turn.draw)
            .ordinal(turn.counter)
            .into_bytes();
        self.delete(key);
        Ok(())
    }

    /// Whether `author`'s frame `turn` waits to place on the row.
    pub(crate) fn session_row_waits(
        &self,
        identity: &str,
        author: u32,
        row: (&str, &str),
        turn: Turn,
    ) -> Result<bool, StorageError> {
        let key = self
            .row_key(identity, author, row)?
            .ordinal(turn.draw)
            .ordinal(turn.counter);
        self.read_with(key, &mut |_| {})
    }

    /// `author`'s frame waiting to place on the row nearest `turn` in `order`, strictly past it:
    /// one seek (`lean/Embedded/Snapshot.lean`, `chained_iff`).
    pub(crate) fn session_row_next(
        &self,
        identity: &str,
        author: u32,
        row: (&str, &str),
        (turn, order): (Turn, lsm::Order),
    ) -> Result<Option<Turn>, StorageError> {
        let prefix = self.row_key(identity, author, row)?;
        let from = prefix
            .clone()
            .ordinal(turn.draw)
            .ordinal(turn.counter)
            .into_bytes();
        let mut out = None;
        self.range(prefix, Some(&from), order, 1, &mut |mut fields, _| {
            out = Some(Turn::new(fields.ordinal()?, fields.ordinal()?));
            Ok(false)
        })?;
        Ok(out)
    }

    fn ask_key(
        &self,
        place: Place<'_>,
        writer: &sequence::Writer,
        counter: u64,
    ) -> Result<Vec<u8>, StorageError> {
        Ok(self
            .place(Table::SessionFields, place)?
            .fixed(&[2])
            .fixed(&writer.0)
            .fixed(&counter.to_be_bytes())
            .into_bytes())
    }

    /// docs/spec/fields/log.yaml, Spent
    pub(crate) fn session_ask_write(
        &mut self,
        place: Place<'_>,
        writer: &sequence::Writer,
        counter: u64,
    ) -> Result<(), StorageError> {
        let key = self.ask_key(place, writer, counter)?;
        self.write(key, Vec::new());
        Ok(())
    }

    pub(crate) fn session_ask_delete(
        &mut self,
        place: Place<'_>,
        writer: &sequence::Writer,
        counter: u64,
    ) -> Result<(), StorageError> {
        let key = self.ask_key(place, writer, counter)?;
        self.delete(key);
        Ok(())
    }

    fn unasked_key(
        &self,
        place: Place<'_>,
        writer: &sequence::Writer,
        counter: u64,
    ) -> Result<Vec<u8>, StorageError> {
        Ok(self
            .place(Table::SessionUnasked, place)?
            .fixed(&writer.0)
            .fixed(&counter.to_be_bytes())
            .into_bytes())
    }

    /// Files another writer's row `place` holds pending, not yet asked of the log.
    pub(crate) fn session_unasked_write(
        &mut self,
        place: Place<'_>,
        writer: &sequence::Writer,
        counter: u64,
    ) -> Result<(), StorageError> {
        let key = self.unasked_key(place, writer, counter)?;
        self.write(key, Vec::new());
        Ok(())
    }

    pub(crate) fn session_unasked_delete(
        &mut self,
        place: Place<'_>,
        writer: &sequence::Writer,
        counter: u64,
    ) -> Result<(), StorageError> {
        let key = self.unasked_key(place, writer, counter)?;
        self.delete(key);
        Ok(())
    }

    /// Takes every row filed pending since the last take, by its place and dot.
    pub(crate) fn session_unasked_take(
        &mut self,
        identity: &str,
    ) -> Result<Vec<(FieldPlace, sequence::Writer, u64)>, StorageError> {
        let prefix = self.scoped(Table::SessionUnasked, identity)?;
        let mut out = Vec::new();
        self.range(
            prefix.clone(),
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut key, _| {
                let table = self.named(Kind::Table, key.ordinal()?)?;
                let id = read_id(&mut key, &table)?;
                let field = self.named(Kind::Field, key.ordinal()?)?;
                let writer = <[u8; sequence::WRITER]>::try_from(key.fixed(sequence::WRITER)?)
                    .map_err(|_| corrupt("an unasked row's writer"))?;
                let counter = key
                    .fixed(8)?
                    .as_array::<8>()
                    .copied()
                    .map(u64::from_be_bytes)
                    .ok_or_else(|| corrupt("an unasked row's counter"))?;
                out.push(((table, id, field), sequence::Writer(writer), counter));
                Ok(true)
            },
        )?;
        self.clear(&prefix);
        Ok(out)
    }

    /// Every row the partition asks of the deployment's log, by its place and dot.
    pub(crate) fn session_asks(
        &self,
        identity: &str,
    ) -> Result<Vec<(FieldPlace, sequence::Writer, u64)>, StorageError> {
        let prefix = self.scoped(Table::SessionFields, identity)?;
        let mut out = Vec::new();
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut key, _| {
                let table = self.named(Kind::Table, key.ordinal()?)?;
                let id = read_id(&mut key, &table)?;
                let field = self.named(Kind::Field, key.ordinal()?)?;
                if key.fixed(1)? != [2] {
                    return Ok(true);
                }
                let writer = <[u8; sequence::WRITER]>::try_from(key.fixed(sequence::WRITER)?)
                    .map_err(|_| corrupt("an ask's writer"))?;
                let counter = key
                    .fixed(8)?
                    .as_array::<8>()
                    .copied()
                    .map(u64::from_be_bytes)
                    .ok_or_else(|| corrupt("an ask's counter"))?;
                out.push(((table, id, field), sequence::Writer(writer), counter));
                Ok(true)
            },
        )?;
        Ok(out)
    }

    /// How many field rows of the partition's frames wait.
    #[cfg(feature = "counters")]
    pub(crate) fn session_waiting(&self, identity: &str) -> Result<usize, StorageError> {
        let prefix = self.scoped(Table::SessionFields, identity)?;
        let mut count = 0;
        self.range(prefix, None, lsm::Order::Asc, usize::MAX, &mut |_, _| {
            count += 1;
            Ok(true)
        })?;
        Ok(count)
    }

    /// docs/spec/fields/conflicts.yaml, Front: whether the held field `name`'s chunks landed at or
    /// past the store's registration.
    pub(crate) fn session_landed(&self, identity: &str, name: &str) -> Result<bool, StorageError> {
        let key = self.scoped(Table::SessionLanded, identity)?.text(name);
        self.read_with(key, &mut |_| {})
    }

    pub(crate) fn session_landed_write(
        &mut self,
        identity: &str,
        name: &str,
    ) -> Result<(), StorageError> {
        let key = self
            .scoped(Table::SessionLanded, identity)?
            .text(name)
            .into_bytes();
        self.write(key, Vec::new());
        Ok(())
    }

    /// The frame of `author` before `before`, the last in turn order.
    pub(crate) fn session_frame_before(
        &self,
        identity: &str,
        author: u32,
        before: Turn,
    ) -> Result<Option<Frame>, StorageError> {
        let prefix = self
            .scoped(Table::SessionFrames, identity)?
            .ordinal(u64::from(author));
        let below = prefix
            .clone()
            .ordinal(before.draw)
            .ordinal(before.counter)
            .into_bytes();
        let mut out = None;
        self.range(
            prefix,
            Some(&below),
            lsm::Order::Desc,
            1,
            &mut |_, bytes| {
                out = Some(chained(bytes)?.0);
                Ok(false)
            },
        )?;
        Ok(out)
    }

    /// The own frame of `author` past `after`, the first in turn order.
    pub(crate) fn session_frame_after(
        &self,
        identity: &str,
        author: u32,
        after: Turn,
    ) -> Result<Option<Frame>, StorageError> {
        let prefix = self
            .scoped(Table::SessionFrames, identity)?
            .ordinal(u64::from(author));
        let past = prefix
            .clone()
            .ordinal(after.draw)
            .ordinal(after.counter)
            .into_bytes();
        let mut out = None;
        self.range(prefix, Some(&past), lsm::Order::Asc, 1, &mut |_, bytes| {
            out = Some(chained(bytes)?.0);
            Ok(false)
        })?;
        Ok(out)
    }

    /// Drops the partition's session: its head, vector, frames, cells and waits.
    pub(crate) fn session_clear(&mut self, identity: &str) -> Result<(), StorageError> {
        for table in [
            Table::Session,
            Table::SessionFrames,
            Table::SessionCells,
            Table::SessionFields,
            Table::SessionUnasked,
            Table::SessionUnfiled,
        ] {
            let prefix = self.scoped(table, identity)?;
            self.clear(&prefix);
        }
        Ok(())
    }
}
