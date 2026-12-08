//! The room's public vocabulary: epochs, named writes, principals, claims, members, deletions and the messages a link carries.

use super::wired::{ROOM_REJECTED, author_decode, author_encode};
use super::{
    Author, Digest, Domain, Effect, Hasher, Head, Header, Key, Proof, Reader, Records, Refusal,
    Tip, Value, Write, Writer,
};

/// docs/spec/sync/peers.yaml, Departed: a row's epoch in a room, named by the arrival frame that
/// opened it, `(room author, room turn, digest)`; a row that never arrived is in none.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Epoch {
    pub author: Author,
    pub turn: u32,
    pub digest: [u8; 32],
}

impl Epoch {
    pub(super) fn encode(&self, out: &mut Writer) {
        author_encode(out, self.author);
        out.u32(self.turn);
        out.raw(&self.digest);
    }

    pub(super) fn decode(input: &mut Reader<'_>) -> Result<Self, Refusal> {
        Ok(Self {
            author: author_decode(input)?,
            turn: input.u32()?,
            digest: input.array()?,
        })
    }
}

/// docs/spec/sync/peers.yaml, Departed: what a write of a row's own cell does to the row's room.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Motion {
    #[default]
    Stay,
    /// The row left this room: the departure, its id alone.
    Depart,
    /// The row arrived whole from the departure of this digest, opening the frame's epoch.
    Arrive([u8; 32]),
    /// The arrival of this digest withdrawn by its author, whose departure lost.
    Withdraw([u8; 32]),
}

/// One write of a frame's body by its cell's name, as the wire carries it and every end names it
/// alike: its table and row, the field (none for the row itself), whether the field is a
/// collaborative field's own fold unit, its effect, the row's epoch its author held it in (none
/// for a row that never arrived, and for the arrival's own writes, which are in the epoch it
/// opens), its motion, and what it writes that a member's reads show (Released): the value a plain
/// field's reset writes (none for an unset), the image an insert writes at its row's own cell (none
/// for a delete or a move), and the field-log row a collaborative field's reset carries (Projected),
/// as bytes; none for a sum, which its effect carries, and for a held field's record.
#[derive(Clone, Debug, PartialEq)]
pub struct Named {
    pub table: String,
    pub row: String,
    pub field: String,
    pub own: bool,
    pub effect: Effect,
    pub epoch: Option<Epoch>,
    pub motion: Motion,
    pub value: Option<Value>,
}

impl Named {
    pub(super) fn encode(&self, out: &mut Writer) {
        out.str(&self.table);
        out.str(&self.row);
        out.str(&self.field);
        out.bool(self.own);
        match self.effect {
            Effect::Reset => out.byte(0),
            Effect::Sum(amount) => {
                out.byte(1);
                out.i64(amount);
            }
        }
        out.option(self.epoch.as_ref(), &mut |out, epoch| epoch.encode(out));
        match self.motion {
            Motion::Stay => out.byte(0),
            Motion::Depart => out.byte(1),
            Motion::Arrive(departure) => {
                out.byte(2);
                out.raw(&departure);
            }
            Motion::Withdraw(arrival) => {
                out.byte(3);
                out.raw(&arrival);
            }
        }
        out.option(self.value.as_ref(), &mut |out, value| {
            out.bytes(&value.encode());
        });
    }

    pub(super) fn decode(input: &mut Reader<'_>) -> Result<Self, Refusal> {
        let (table, row, field, own) = (input.str()?, input.str()?, input.str()?, input.bool()?);
        let effect = match input.byte()? {
            0 => Effect::Reset,
            1 => Effect::Sum(input.i64()?),
            _ => return Err(input.refusal_at(input.at(), "a room write's effect")),
        };
        let epoch = input.option(&mut Epoch::decode)?;
        let motion = match input.byte()? {
            0 => Motion::Stay,
            1 => Motion::Depart,
            2 => Motion::Arrive(input.array()?),
            3 => Motion::Withdraw(input.array()?),
            _ => return Err(input.refusal_at(input.at(), "a room write's motion")),
        };
        let value = input.option(&mut |input| Value::decode(&input.bytes()?))?;
        Ok(Self {
            table,
            row,
            field,
            own,
            effect,
            epoch,
            motion,
            value,
        })
    }
}

/// docs/spec/sync/peers.yaml, Ranked, Superseded: the principal record a room frame projects, its
/// writer (the sequence writer its replica derives) and its counter, which its signed header
/// states.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Principal {
    pub writer: [u8; 17],
    pub counter: u64,
}

impl Principal {
    /// The record `counter` of the replica `replica`, under the writer it derives.
    #[must_use]
    pub fn replica(replica: &[u8; 16], counter: u64) -> Self {
        Self {
            writer: sequence::Writer::replica(&value::Hex::encode(replica)).0,
            counter,
        }
    }

    /// The record whose room frame of `room` is the signed header `header`, where it decodes.
    #[must_use]
    pub fn framed(room: &str, header: &[u8]) -> Option<Self> {
        Header::decode(header, super::digest(room, header))
            .ok()
            .map(|header| Self::of(&header))
    }

    pub(super) const fn of(header: &Header) -> Self {
        Self {
            writer: header.writer,
            counter: header.counter,
        }
    }
}

/// docs/spec/sync/peers.yaml, Superseded: a foreign room record this end placed undecided whose
/// cells a record of this device's overwrote: its principal, its signed header's bytes and
/// signature, and the cells overwritten in plain, each `(table, row, field)`, which the record's
/// push names so the deployment can refuse the foreign record should it arrive later.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Claim {
    pub principal: Principal,
    pub header: Vec<u8>,
    pub signature: [u8; 64],
    pub cells: Vec<Place>,
}

/// A cell in plain: its table, its row and its field.
pub type Place = (String, String, String);

/// A room member device as the verified logs name it: its key and its room author.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Device {
    pub key: Key,
    pub author: Author,
}

/// A room member account as the verified logs name it: its root, the digest of the audience-log
/// entry that admitted it, and its devices.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub root: Key,
    pub admitted: Key,
    pub devices: Vec<Device>,
}

/// docs/spec/sync/keys.yaml, Added; docs/spec/sync/peers.yaml, Room: a membership delete in its
/// signed form: the removed account's root, the audience log's length when its remover's own run
/// deleted the row, and the remover's room author, signed by the remover's device key. Its digest
/// is what frames carry while no ordered `Remove` replaces it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Deletion {
    pub root: Key,
    pub at: u32,
    pub remover: Author,
    pub signature: [u8; 64],
}

impl Deletion {
    /// What the remover signs: `sync/room-frame` over the room's id, an empty part no header is,
    /// then the delete, so no delete's digest is a frame's.
    #[must_use]
    pub fn statement(name: &str, account: &Key, at: u32, remover: Author) -> Digest {
        let mut hasher = Hasher::new(Domain::ROOM_FRAME);
        hasher
            .bytes(name.as_bytes())
            .bytes(&[])
            .fixed(account)
            .fixed(&at.to_le_bytes())
            .fixed(&remover.account.to_le_bytes())
            .fixed(&remover.device.to_le_bytes());
        hasher.finish()
    }

    pub(super) fn encode(&self, out: &mut Writer) {
        out.raw(&self.root);
        out.u32(self.at);
        author_encode(out, self.remover);
        out.raw(&self.signature);
    }

    pub(super) fn decode(input: &mut Reader<'_>) -> Result<Self, Refusal> {
        Ok(Self {
            root: input.array::<32>()?,
            at: input.u32()?,
            remover: author_decode(input)?,
            signature: input.array::<64>()?,
        })
    }
}

/// What a room stream carries, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(
    target_pointer_width = "64",
    expect(
        clippy::large_enum_variant,
        reason = "a message is built to be sent or read once, and travels boxed in `Out::Send`; a frame is most of what a stream carries"
    )
)]
pub enum Message {
    /// The turn past the greatest this end holds of each author, with the author's chain before
    /// that turn (docs/spec/sync/peers.yaml, Forked), the successions and newest audience log
    /// length this end holds, past which no frame is streamed to it, and the successions of the
    /// first root it holds a log of, before which none is (docs/spec/sync/peers.yaml, Room).
    Hello {
        vector: Vec<(Author, u32, [u8; 32])>,
        log: (u32, u32),
        first: u32,
    },
    /// A membership delete this end holds, in its signed form.
    Delete { deletion: Deletion },
    /// A frame's signed header and its signature, with its writes where the sending end holds
    /// them (docs/spec/sync/peers.yaml, Projected, Forked).
    Frame {
        header: Header,
        signature: [u8; 64],
        writes: Option<Vec<Write>>,
    },
    /// Turns of authors the far end does not take from this end.
    Heads { heads: Vec<Head> },
    /// The far end took the last `Heads`.
    Acked,
    /// Stream `author`'s frames from `from` on: this link is now the author's upstream.
    Take { author: Author, from: u32 },
    /// docs/spec/sync/peers.yaml, Forked: two headers of one author its chain cannot hold both of,
    /// each with its signature.
    Proof { proof: Box<Proof> },
    /// docs/spec/sync/peers.yaml, Forked: an author's signed headers this end holds up to the turn
    /// where its chain and the far end's `hello` differ, a page of Convex's array bound each, for
    /// the far end to find the first turn the two chains split at.
    Chain { headers: Vec<(Header, [u8; 64])> },
    /// docs/spec/sync/peers.yaml, Room, Keyrings: what this end holds of the room's audience
    /// keyring, after `Hello` and again as it moves; `reply` answers the far end's.
    Tips { tips: Vec<Tip>, reply: bool },
    /// docs/spec/sync/peers.yaml, Room, Keyrings: the audience's log entries and sender records
    /// the far end's tips showed it lacks.
    Keys { records: Vec<Records> },
    /// docs/spec/sync/peers.yaml, Released: the records whose cells this end still shows, sent as
    /// a link opens, a page of Convex's array bound each, for the far end to answer with the
    /// verdicts it holds of them.
    Undecided { records: Vec<(Author, u32)> },
    /// docs/spec/sync/peers.yaml, Released, Signed: `author`'s `rejected` of its record at `turn`,
    /// the signature of [`statement`] over the frame's digest by a device key of the author's
    /// account.
    Rejected {
        author: Author,
        turn: u32,
        signature: [u8; 64],
    },
    /// docs/spec/sync/peers.yaml, Released: this end holds the verdict of `author`'s frame at
    /// `turn` that the link brought, so the far end may count this device told.
    Holds { author: Author, turn: u32 },
}

/// docs/spec/sync/peers.yaml, Released: what an author's device key signs of its room frame
/// `digest` rejected, under the statement domain beside the session's verdicts
/// (`crate::link::wire`), whose tags it does not share.
#[must_use]
pub fn statement(digest: &[u8; 32]) -> Vec<u8> {
    let mut out = Writer::with_capacity(33);
    out.byte(ROOM_REJECTED);
    out.raw(digest);
    out.finish()
}
