//! One room's stream at this end (docs/spec/sync/peers.yaml, Room, Projected, Fingers, Observed):
//! the room order (`storage::room`) its frames place in, the links to the room's members, which a
//! member's key alone opens, and what crosses each of them. A frame this end wrote or took crosses
//! a link only to a member account no membership delete this end holds removed (Room), the delete
//! streamed before the first frame carrying it; its body only within the far member's lease, else
//! its signed header alone (Projected). Each link takes an author's frames from the one link it
//! chose as the author's upstream and hears the author's heads from every other, so a withholder
//! is passed on evidence (Fingers), and the witness steps through the room's accounts on this end's
//! own session events. The machine keeps no timer: every move is an input's (Principle 3).
//!
//! On the wire (`Stream::encode`, `Stream::bytes`) a message is its length, then its body; a
//! frame's header travels as the bytes its author signed, its writes by their cells' names, so
//! each end numbers its cells its own way. A frame is checked at the wire before anything takes
//! it: its digest is `sync/room-frame` over the room's id, the audience row's, and the header's
//! bytes, its signature the device key's the room's logs give its author, and its body's digest
//! `sync/room-body` over the room's id and its named writes (docs/spec/sync/peers.yaml, Room,
//! Signed); a frame that fails either is forged and refuses its link.

use std::collections::{BTreeMap, BTreeSet};

use sequence::room::Header;
pub use sequence::room::{Author, Era, Marks, Reference};
use storage::Writes;
use storage::push::{Image, Push};
pub use storage::room::Proof;
use storage::room::{Effect, Frame, Hold, Pruned, Room, Sign, Taken, Write};
use storage::{EmbeddedStore, StorageError};
use value::{Digest, Domain, Hasher, Reader, Refusal, Value, Writer};

use super::BOUND;
use super::fingers::{Head, Heads, Overlay, Route, Routes, Seat, Witness};
use super::inbound::{Inbound, Next};
use super::lease::Leased;
use super::tree::Key;
use super::wire::{self, Records, Tip};

/// docs/spec/sync/peers.yaml, Projected: the deployment's last answer to a member, as the lease it
/// signed: whether every write of a frame's body, by its cell's name, is an edit the member's
/// query would show as that answer with the body applied.
pub trait Lease {
    fn covers(&self, account: u32, writes: &[Named]) -> bool;
    /// Whether the member's lease read the top field `field` of the row `(table, row)`: while an
    /// undecided frame writes such a field of a row, the lease is void for every body on the row.
    fn read(&self, account: u32, table: &str, row: &str, field: &str) -> bool;
}

/// docs/spec/sync/peers.yaml, Departed: a row's epoch in a room, named by the arrival frame that
/// opened it, `(room author, room turn, digest)`; a row that never arrived is in none.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Epoch {
    pub author: Author,
    pub turn: u32,
    pub digest: [u8; 32],
}

impl Epoch {
    fn encode(&self, out: &mut Writer) {
        author_encode(out, self.author);
        out.u32(self.turn);
        out.raw(&self.digest);
    }

    fn decode(input: &mut Reader<'_>) -> Result<Self, Refusal> {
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
    fn encode(&self, out: &mut Writer) {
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

    fn decode(input: &mut Reader<'_>) -> Result<Self, Refusal> {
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

    const fn of(header: &Header) -> Self {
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

    fn encode(&self, out: &mut Writer) {
        out.raw(&self.root);
        out.u32(self.at);
        author_encode(out, self.remover);
        out.raw(&self.signature);
    }

    fn decode(input: &mut Reader<'_>) -> Result<Self, Refusal> {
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
    /// that turn (docs/spec/sync/peers.yaml, Forked), and the successions and newest audience log
    /// length this end holds, past which no frame is streamed to it (docs/spec/sync/peers.yaml,
    /// Room).
    Hello {
        vector: Vec<(Author, u32, [u8; 32])>,
        log: (u32, u32),
    },
    /// A membership delete this end holds, in its signed form.
    Delete { deletion: Deletion },
    /// A frame's signed header and its signature, with its writes where the far end's lease
    /// covers them.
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
    /// docs/spec/sync/peers.yaml, Projected: a lease the deployment signed with an answer to the
    /// sending member, its bytes as the answer carried them, presented at link open.
    Lease { lease: Vec<u8> },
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

/// The statement tag of a room verdict, apart from the session's `rejected` (1) and `noted` (2).
const ROOM_REJECTED: u8 = 3;

/// docs/spec/sync/peers.yaml, Keyrings: tips a link told: the link, its tips of the room's
/// audience keyring, and whether they answer this end's.
pub type Told = (u32, Vec<Tip>, bool);

const HELLO: u64 = 0;
const DELETE: u64 = 1;
const FRAME: u64 = 2;
const HEADS: u64 = 3;
const ACKED: u64 = 4;
const TAKE: u64 = 5;
const LEASE: u64 = 6;
const PROOF: u64 = 7;
const TIPS: u64 = 8;
/// The tag a `Keys` message's body opens with.
pub const KEYS: u64 = 9;
const UNDECIDED: u64 = 10;
const REJECTED: u64 = 11;
const CHAIN: u64 = 12;
/// The tag of a unit's landing the store keeps, past every tag the wire carries.
const LANDED: u64 = 13;

/// A message as the wire carries it, its frames' writes named.
enum Wired {
    Message(Message),
    Frame {
        header: Header,
        signature: [u8; 64],
        writes: Option<Vec<Named>>,
    },
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn undecoded() -> StorageError {
    StorageError::IncompatibleStore("a kept room frame does not decode".to_owned())
}

fn author_encode(out: &mut Writer, author: Author) {
    out.u32(author.account);
    out.u32(author.device);
}

fn author_decode(input: &mut Reader<'_>) -> Result<Author, Refusal> {
    Ok(Author {
        account: input.u32()?,
        device: input.u32()?,
    })
}

fn header_bytes(header: &Header) -> Vec<u8> {
    let mut out = Writer::new();
    header.encode(&mut out);
    out.finish()
}

/// docs/spec/sync/peers.yaml, Room: what the author's device key signs of a frame, `sync/room-frame`
/// over the room's id and the header's bytes.
#[must_use]
pub fn digest(room: &str, header: &[u8]) -> Digest {
    let mut hasher = Hasher::new(Domain::ROOM_FRAME);
    hasher.bytes(room.as_bytes()).bytes(header);
    hasher.finish()
}

/// docs/spec/sync/peers.yaml, Projected: a frame's body digest, `sync/room-body` over the room's id
/// and its writes by name, which its header carries.
#[must_use]
pub fn body(room: &str, writes: &[Named]) -> Digest {
    let mut hasher = Hasher::new(Domain::ROOM_BODY);
    hasher.bytes(room.as_bytes()).written(&mut |out| {
        out.count(writes.len());
        for write in writes {
            write.encode(out);
        }
    });
    hasher.finish()
}

fn signed_encode(out: &mut Writer, (header, signature): &(Header, [u8; 64])) {
    out.bytes(&header_bytes(header));
    out.raw(signature);
}

fn signed_decode(input: &mut Reader<'_>, room: &str) -> Result<(Header, [u8; 64]), Refusal> {
    let bytes = input.slice()?;
    let header = Header::decode(bytes, digest(room, bytes))?;
    Ok((header, input.array::<64>()?))
}

impl Wired {
    fn encode(&self) -> Vec<u8> {
        let mut body = Writer::new();
        self.body(&mut body);
        let body = body.finish();
        let mut out = Writer::with_capacity(body.len() + 10);
        out.count(body.len());
        out.raw(&body);
        out.finish()
    }

    fn body(&self, out: &mut Writer) {
        let message = match self {
            Self::Frame {
                header,
                signature,
                writes,
            } => {
                out.u64(FRAME);
                signed_encode(out, &(header.clone(), *signature));
                out.option(writes.as_ref(), &mut |out, writes| {
                    out.count(writes.len());
                    for write in writes {
                        write.encode(out);
                    }
                });
                return;
            }
            Self::Message(message) => message,
        };
        match message {
            Message::Hello { vector, log } => {
                out.u64(HELLO);
                out.count(vector.len());
                for (author, turn, chain) in vector {
                    author_encode(out, *author);
                    out.u32(*turn);
                    out.raw(chain);
                }
                out.u32(log.0);
                out.u32(log.1);
            }
            Message::Delete { deletion } => {
                out.u64(DELETE);
                deletion.encode(out);
            }
            Message::Frame { .. } => {}
            Message::Heads { heads } => {
                out.u64(HEADS);
                out.count(heads.len());
                for head in heads {
                    out.u64(head.author);
                    out.u32(head.turn);
                }
            }
            Message::Acked => out.u64(ACKED),
            Message::Take { author, from } => {
                out.u64(TAKE);
                author_encode(out, *author);
                out.u32(*from);
            }
            Message::Lease { lease } => {
                out.u64(LEASE);
                out.bytes(lease);
            }
            Message::Proof { proof } => {
                out.u64(PROOF);
                signed_encode(out, &proof.first);
                signed_encode(out, &proof.second);
            }
            Message::Tips { tips, reply } => {
                out.u64(TIPS);
                out.bool(*reply);
                wire::tips(out, tips);
            }
            Message::Keys { records } => {
                out.u64(KEYS);
                out.list(records, &mut |out, records| wire::keys(out, records));
            }
            Message::Undecided { records } => {
                out.u64(UNDECIDED);
                out.count(records.len());
                for (author, turn) in records {
                    author_encode(out, *author);
                    out.u32(*turn);
                }
            }
            Message::Rejected {
                author,
                turn,
                signature,
            } => {
                out.u64(REJECTED);
                author_encode(out, *author);
                out.u32(*turn);
                out.raw(signature);
            }
            Message::Chain { headers } => {
                out.u64(CHAIN);
                out.count(headers.len());
                for signed in headers {
                    signed_encode(out, signed);
                }
            }
        }
    }

    fn decode(bytes: &[u8], room: &str) -> Result<Self, Refusal> {
        let mut input = Reader::new(bytes);
        let wired = match input.tag(CHAIN + 1)? {
            HELLO => Self::Message(Message::Hello {
                vector: input.list(&mut |input| {
                    Ok((author_decode(input)?, input.u32()?, input.array::<32>()?))
                })?,
                log: (input.u32()?, input.u32()?),
            }),
            DELETE => Self::Message(Message::Delete {
                deletion: Deletion::decode(&mut input)?,
            }),
            FRAME => {
                let (header, signature) = signed_decode(&mut input, room)?;
                let writes = input.option(&mut |input| input.list(&mut Named::decode))?;
                Self::Frame {
                    header,
                    signature,
                    writes,
                }
            }
            HEADS => Self::Message(Message::Heads {
                heads: input.list(&mut |input| {
                    Ok(Head {
                        author: input.u64()?,
                        turn: input.u32()?,
                    })
                })?,
            }),
            ACKED => Self::Message(Message::Acked),
            TAKE => Self::Message(Message::Take {
                author: author_decode(&mut input)?,
                from: input.u32()?,
            }),
            LEASE => Self::Message(Message::Lease {
                lease: input.bytes()?,
            }),
            PROOF => Self::Message(Message::Proof {
                proof: Box::new(Proof {
                    first: signed_decode(&mut input, room)?,
                    second: signed_decode(&mut input, room)?,
                }),
            }),
            TIPS => Self::Message(Message::Tips {
                reply: input.bool()?,
                tips: wire::decode_tips(&mut input)?,
            }),
            KEYS => Self::Message(Message::Keys {
                records: input.list(&mut |input| wire::decode_keys(input))?,
            }),
            UNDECIDED => Self::Message(Message::Undecided {
                records: input.list(&mut |input| Ok((author_decode(input)?, input.u32()?)))?,
            }),
            REJECTED => Self::Message(Message::Rejected {
                author: author_decode(&mut input)?,
                turn: input.u32()?,
                signature: input.array::<64>()?,
            }),
            _ => Self::Message(Message::Chain {
                headers: input.list(&mut |input| signed_decode(input, room))?,
            }),
        };
        input.finish()?;
        Ok(wired)
    }
}

/// docs/spec/sync/peers.yaml, Ranked: one fold unit's answer as the store keeps it, landed whole:
/// its row, its name (empty for the row's plain fields), its marks, each cell's name with its
/// source and the op index of the write that stands there, and the rows its sources inserted under
/// their authors' minted ids (Released), so a reopen lands it again as it first landed.
struct Landing {
    table: String,
    row: String,
    unit: String,
    marks: Marks,
    cells: Vec<(String, Option<(Reference, u32)>)>,
    minted: Vec<String>,
}

impl Landing {
    /// Its stored form: its length, then [`LANDED`] and its fields.
    fn encode(&self) -> Vec<u8> {
        let mut body = Writer::new();
        body.u64(LANDED);
        body.str(&self.table);
        body.str(&self.row);
        body.str(&self.unit);
        self.marks.encode(&mut body);
        body.count(self.cells.len());
        for (name, source) in &self.cells {
            body.str(name);
            body.option(source.as_ref(), &mut |out, (reference, op)| {
                reference.encode(out);
                out.u32(*op);
            });
        }
        body.list(&self.minted, &mut |out, minted| out.str(minted));
        let body = body.finish();
        let mut out = Writer::with_capacity(body.len() + 10);
        out.count(body.len());
        out.raw(&body);
        out.finish()
    }

    /// A stored landing's body past its tag.
    fn decode(input: &mut Reader<'_>) -> Result<Self, Refusal> {
        let (table, row, unit) = (input.str()?, input.str()?, input.str()?);
        let marks = Marks::read(input)?;
        let cells = input.list(&mut |input| {
            Ok((
                input.str()?,
                input.option(&mut |input| Ok((Reference::read(input)?, input.u32()?)))?,
            ))
        })?;
        let minted = input.list(&mut |input| input.str())?;
        input.finish()?;
        Ok(Self {
            table,
            row,
            unit,
            marks,
            cells,
            minted,
        })
    }
}

/// docs/spec/storage/durability.md, Marker: what the store keeps of a room, by place: the entries
/// written and the places dropped since the store last took them, the next place, and where each
/// frame's entries, each verdict, each unit's last landing and each delete held stand, so a decided
/// frame's entries are rewritten or dropped in place and a unit keeps one landing.
#[derive(Default)]
struct Kept {
    next: u64,
    written: Vec<(u64, Vec<u8>)>,
    dropped: Vec<u64>,
    frames: BTreeMap<(Author, u32), Vec<u64>>,
    verdicts: BTreeMap<(Author, u32), u64>,
    landings: BTreeMap<(String, String, String), u64>,
    deletes: BTreeMap<[u8; 32], u64>,
    /// docs/spec/sync/peers.yaml, Forked: where the proof of least cut of each author stands.
    proofs: BTreeMap<Author, u64>,
}

impl Kept {
    fn push(&mut self, entry: Vec<u8>) -> u64 {
        let at = self.next;
        self.next = self.next.saturating_add(1);
        self.written.push((at, entry));
        at
    }

    fn frame(&mut self, key: (Author, u32), entry: Vec<u8>) {
        let at = self.push(entry);
        self.frames.entry(key).or_default().push(at);
    }

    fn verdict(&mut self, key: (Author, u32), entry: Vec<u8>) {
        let at = self.push(entry);
        if let Some(before) = self.verdicts.insert(key, at) {
            self.dropped.push(before);
        }
    }

    fn landing(&mut self, unit: (String, String, String), entry: Vec<u8>) {
        let at = self.push(entry);
        if let Some(before) = self.landings.insert(unit, at) {
            self.dropped.push(before);
        }
    }

    fn delete(&mut self, digest: [u8; 32], entry: Vec<u8>) {
        let at = self.push(entry);
        if let Some(before) = self.deletes.insert(digest, at) {
            self.dropped.push(before);
        }
    }

    fn proof(&mut self, author: Author, entry: Vec<u8>) {
        let at = self.push(entry);
        if let Some(before) = self.proofs.insert(author, at) {
            self.dropped.push(before);
        }
    }

    fn undelete(&mut self, digest: &[u8; 32]) {
        if let Some(at) = self.deletes.remove(digest) {
            self.dropped.push(at);
        }
    }

    /// `key`'s frame kept as its signed header alone, `entry`, at the place it was first kept.
    fn headed(&mut self, key: (Author, u32), entry: Vec<u8>) {
        let places = self.frames.remove(&key).unwrap_or_default();
        let at = match places.split_first() {
            Some((at, rest)) => {
                self.dropped.extend_from_slice(rest);
                self.written.push((*at, entry));
                *at
            }
            None => self.push(entry),
        };
        self.frames.insert(key, vec![at]);
    }

    /// `key`'s frame kept no more; its verdict, where it has one, stays until it retires.
    fn gone(&mut self, key: (Author, u32)) {
        self.dropped
            .extend(self.frames.remove(&key).unwrap_or_default());
    }

    /// `key`'s verdict kept no more.
    fn unverdict(&mut self, key: (Author, u32)) {
        self.dropped.extend(self.verdicts.remove(&key));
    }

    /// An entry `at` the store kept, read again: where it stands.
    fn read(&mut self, at: u64) {
        self.next = self.next.max(at.saturating_add(1));
    }
}

/// docs/spec/sync/peers.yaml, Room: what holding a membership delete did.
enum Deleted {
    /// It failed a check: never held.
    Refused,
    /// Its account's delete was held already.
    Held,
    /// Held now, under its statement's digest.
    New([u8; 32]),
}

/// docs/spec/sync/peers.yaml, Ranked: one fold unit an answer carried, by name: its plain fields
/// (empty) or one collaborative field, its marks, and each cell's name and source.
pub type Unit = (String, Marks, Vec<(String, Option<Reference>)>);

/// The room rows an answer carried (`Answer.rooms` of `packages/embedded/src/server/answer.ts`):
/// each row's table, hosted id and fold units.
///
/// # Errors
/// Bytes that are not that encoding.
pub fn units(bytes: &[u8]) -> Result<Vec<(String, String, Vec<Unit>)>, Refusal> {
    let mut input = Reader::new(bytes);
    let count = input.count()?;
    let mut rows = Vec::new();
    for _ in 0..count {
        let table = input.str()?;
        let row = input.str()?;
        let held = input.count()?;
        let mut units = Vec::new();
        for _ in 0..held {
            let unit = input.str()?;
            let marks = Marks::read(&mut Reader::new(input.slice()?))?;
            let mut sources = Reader::new(input.slice()?);
            let kept = sources.count()?;
            let references = (0..kept)
                .map(|_| Reference::read(&mut sources))
                .collect::<Result<Vec<_>, Refusal>>()?;
            let cells = input.count()?;
            let cells = (0..cells)
                .map(|_| {
                    let name = input.str()?;
                    // An index into the sources, not a count of what follows: the last cell's
                    // may pass the bytes left.
                    let at = usize::try_from(input.u32()?).unwrap_or(usize::MAX);
                    Ok((name, references.get(at).copied()))
                })
                .collect::<Result<Vec<_>, Refusal>>()?;
            units.push((unit, marks, cells));
        }
        rows.push((table, row, units));
    }
    input.finish()?;
    Ok(rows)
}

/// What the stream asks of its host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Out {
    Send {
        link: u32,
        message: Box<Message>,
    },
    /// docs/spec/storage/durability.md, Marker: the store syncs its room frames before the bytes
    /// queued after this leave.
    Fence,
    /// Dial this member device: a finger, or the witness's step.
    Dial {
        key: Key,
    },
    /// The link's key is no member's: closed `identity`.
    Refuse {
        link: u32,
    },
    /// docs/spec/sync/peers.yaml, Signed, Bounded: the link sent a frame, proof or lease no key of
    /// the room signs, bytes that do not decode, or a message past the bound: closed.
    Fault {
        link: u32,
    },
    /// docs/spec/sync/peers.yaml, Projected: a member's lease its link presented, its signature
    /// verified under the lease key it names, which the host holds against the deployment's.
    Leased {
        account: u32,
        lease: Box<Leased>,
    },
}

/// A placed write by its author, turn and op index.
type Op = (Author, u32, u32);

/// What a placed write carries that a collaborative cell's render offers: another device's held
/// record, another account's field-log row.
#[derive(Clone, Copy, Debug, Default)]
struct Carries {
    held: bool,
    row: bool,
}

/// The placed writes a collaborative cell's last render took in, every author's, with what each
/// carries, and how many carry a held record and a field-log row.
#[derive(Default)]
struct Logged {
    writes: BTreeMap<Op, Carries>,
    held: usize,
    rows: usize,
}

/// What the stream counted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub bodies: u64,
    pub headers: u64,
    /// Frames this end would have sent to an account a delete or `Remove` it holds removed.
    pub withheld: u64,
    /// docs/spec/sync/peers.yaml, Room: frames held back from a link whose far end's log their
    /// anchor is past.
    pub ahead: u64,
    pub heads: u64,
    pub taken: u64,
    /// Frames the room refused or convicted.
    pub refused: u64,
    /// Frames, proofs and leases whose signature or body did not verify.
    pub forged: u64,
    /// Proofs that convicted an author.
    pub proofs: u64,
    /// Bytes the wire carried in and out, and those moved inside a link's unread bytes.
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub copied: u64,
    /// docs/spec/sync/peers.yaml, Keyrings: the tips messages and key records sent, and the
    /// records' bytes.
    pub tips: u64,
    pub keys: u64,
    pub key_bytes: u64,
    /// docs/spec/sync/peers.yaml, Released: `rejected` verdicts taken, those dropped for a frame
    /// this end does not hold, and those sent answering a link's `Undecided`.
    pub verdicts: u64,
    pub dropped: u64,
    pub answered: u64,
    /// The placed writes collaborative cells' renders took in or let go.
    pub rendered: u64,
}

struct Far {
    author: Author,
    takes: BTreeSet<Author>,
    /// The turn past the greatest the far end's `hello` showed it holds of each author.
    vector: BTreeMap<Author, u32>,
    /// docs/spec/sync/peers.yaml, Forked: the cut of each proof sent on this link.
    proved: BTreeMap<Author, u32>,
    /// docs/spec/sync/peers.yaml, Room: the successions and newest audience log length the far
    /// end's `hello` or tips showed it holds, none before its `hello`; and the frames held back
    /// from it, anchored past that log, by successions, anchor, author and turn.
    log: Option<(u32, u32)>,
    ahead: BTreeSet<(u32, u32, Author, u32)>,
    inbound: Inbound,
}

/// docs/spec/sync/peers.yaml, Departed: where a row stands in this room at this end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presence {
    /// The row renders here in its current epoch, none for a row that never arrived.
    Here(Option<Epoch>),
    /// A departure stands in the row's current epoch: the row is withheld here
    /// (fields/disclosure.yaml, Withheld).
    Departed,
    /// Two live arrivals of the row, neither decided: it renders in neither until a withdrawal or
    /// the deployment's answer.
    HeldOut,
}

/// docs/spec/sync/peers.yaml, Departed: one row's moves this room's frames hold.
#[derive(Default)]
struct Moves {
    /// Each arrival by its frame: the epoch it opened, the departure it names, and the plain fold
    /// unit its marks decide it at.
    arrivals: BTreeMap<(Author, u32), (Epoch, [u8; 32], u32)>,
    /// Each departure by its frame: the epoch it left and its op index there.
    departures: BTreeMap<(Author, u32), (Option<Epoch>, u32)>,
    /// Each arrival digest withdrawn, by the authors that withdrew it.
    withdrawn: BTreeMap<[u8; 32], BTreeSet<Author>>,
}

/// docs/spec/sync/peers.yaml, Departed: each row's moves, the motion each frame's write of a
/// row's own cell made, the rows whose departures moved since [`Stream::lost`] last read them,
/// this end's own departures it found lost, and its own arrivals by the departure each names.
#[derive(Default)]
struct Moved {
    rows: BTreeMap<(String, String), Moves>,
    motions: BTreeMap<(Author, u32, u32), Motion>,
    contested: BTreeSet<(String, String)>,
    lost: BTreeSet<[u8; 32]>,
    own: BTreeMap<[u8; 32], (String, String, Epoch)>,
}

impl Moved {
    /// A frame's named writes numbered in `cells`, each in the epoch it states, an arrival's own
    /// writes of its row in the epoch the arrival opens; its motions noted. `me` is this end's
    /// author, whose arrivals a lost departure withdraws.
    fn admit(
        &mut self,
        cells: &mut Cells,
        me: Author,
        header: &Header,
        named: &[Named],
    ) -> Vec<Write> {
        let key = (header.author, header.turn);
        let opened = Epoch {
            author: header.author,
            turn: header.turn,
            digest: header.digest,
        };
        let arrived: BTreeSet<(&str, &str)> = named
            .iter()
            .filter(|write| matches!(write.motion, Motion::Arrive(_)))
            .map(|write| (write.table.as_str(), write.row.as_str()))
            .collect();
        let mut writes = Vec::with_capacity(named.len());
        for (op, write) in named.iter().enumerate() {
            let epoch = if arrived.contains(&(write.table.as_str(), write.row.as_str())) {
                Some(opened)
            } else {
                write.epoch
            };
            let (unit, cell) = cells.cell(&write.table, &write.row, &write.field, write.own, epoch);
            writes.push(Write {
                unit,
                cell,
                effect: write.effect,
            });
            if write.motion == Motion::Stay {
                continue;
            }
            self.motions.insert((key.0, key.1, cell), write.motion);
            let row = (write.table.clone(), write.row.clone());
            let held = self.rows.entry(row.clone()).or_default();
            match write.motion {
                Motion::Arrive(departure) => {
                    held.arrivals.insert(key, (opened, departure, unit));
                    if header.author == me {
                        self.own.insert(departure, (row.0, row.1, opened));
                    }
                }
                Motion::Depart => {
                    held.departures
                        .insert(key, (write.epoch, u32::try_from(op).unwrap_or(u32::MAX)));
                    self.contested.insert(row);
                }
                Motion::Withdraw(arrival) => {
                    held.withdrawn
                        .entry(arrival)
                        .or_default()
                        .insert(header.author);
                }
                Motion::Stay => {}
            }
        }
        writes
    }
}

/// docs/spec/sync/peers.yaml, Room: one room's stream.
pub struct Stream {
    room: Room,
    /// The room's id, its audience row's, which a successor root keeps.
    name: String,
    /// The root of the audience keyring the room is seated from: the one keyring its links tell
    /// tips and carry records of (docs/spec/sync/peers.yaml, Room, Keyrings).
    ring: Key,
    /// This end's tip of that keyring, as its host last told it; the tips each link told that its
    /// host has not answered, and the key records links brought that it has not taken.
    tips: Vec<Tip>,
    asked: Vec<Told>,
    brought: Vec<(u32, Records)>,
    me: Author,
    key: Key,
    secret: Key,
    members: BTreeMap<Key, Author>,
    /// The device key the room's logs give each author.
    keys: BTreeMap<Author, Key>,
    cells: Cells,
    /// This device's leases, presented to each link as it opens.
    leases: Vec<Vec<u8>>,
    /// docs/spec/storage/durability.md, Marker: what the store keeps of the room.
    kept: Kept,
    /// docs/spec/sync/peers.yaml, Released: this device's own records framed here whose answer has
    /// not come, by `(writer, counter)`: a verdict may yet go round for them, so their frames stay
    /// while it is owed.
    owed: BTreeSet<([u8; 17], u64)>,
    accounts: BTreeMap<u32, Vec<Key>>,
    roots: BTreeMap<Key, u32>,
    /// The account the witness's step in flight dialed.
    stepping: Option<u32>,
    overlay: Overlay,
    witness: Witness,
    links: BTreeMap<u32, Far>,
    routes: Routes,
    heads: Heads,
    /// The membership deletes this end holds that no ordered `Remove` has yet replaced, by digest:
    /// at most one an account, so never more than the log has members.
    deletes: BTreeMap<[u8; 32], (u32, Deletion)>,
    /// Each account root the logs ever seated here, with its account place: an ordered `Remove`
    /// names the root of an account the logs no longer seat.
    places: BTreeMap<Key, u32>,
    /// The accounts a delete this end holds or an ordered `Remove` removed.
    withheld: BTreeSet<u32>,
    /// docs/spec/sync/peers.yaml, Observed: the member devices whose frames show each delete held.
    carriers: BTreeMap<[u8; 32], BTreeSet<Author>>,
    out: Vec<Out>,
    pub counts: Counts,
    moved: Moved,
    /// docs/spec/sync/peers.yaml, Released: the value each held frame's write sets, by its author,
    /// turn and op index, which a render shows and a relay sends on.
    values: BTreeMap<(Author, u32), Vec<Option<Value>>>,
    /// The writes each collaborative cell's last render took in, so one a verdict takes back
    /// since is asked of the deployment's log (fields/log.yaml, Spent).
    logged: BTreeMap<u32, Logged>,
    /// How many of `logged`'s writes each record has: a frame pruned while a cell's last render
    /// offered it keeps its values, `spent`, until the render that takes it back has read them, so
    /// its taken or dropped rows still reach the store.
    offered: BTreeMap<(Author, u32), u32>,
    spent: BTreeSet<(Author, u32)>,
    /// docs/spec/sync/peers.yaml, Released: each `rejected` this end holds, its author's
    /// signature, of a frame it holds or one pruned since, until every seated device may hold it.
    rejections: BTreeMap<(Author, u32), [u8; 64]>,
    /// docs/spec/sync/peers.yaml, Released: the seated devices each verdict went to, or came from,
    /// on a link whose far end holds its frame.
    told: BTreeMap<(Author, u32), BTreeSet<Author>>,
    /// docs/spec/sync/peers.yaml, Superseded: each cell of a foreign record an own record claimed,
    /// by the push of the first own record that overwrote it, which alone claims it.
    claimants: BTreeMap<(Author, u32, Place), String>,
    /// The claims each own push not yet settled made, so a refused push's claims are free again.
    claimed: BTreeMap<String, Vec<(Author, u32, Place)>>,
}

fn packed(author: Author) -> u64 {
    (u64::from(author.account) << 32) | u64::from(author.device)
}

fn unpacked(author: u64) -> Author {
    Author {
        account: u32::try_from(author >> 32).unwrap_or(u32::MAX),
        device: u32::try_from(author & u64::from(u32::MAX)).unwrap_or(u32::MAX),
    }
}

impl Stream {
    /// The stream of the room `name`, its audience row's id, whose ring the keyring root `ring`
    /// places, at the device `key`, whose author the verified logs make `me`, among `members`;
    /// `secret` keys the witness's order.
    #[must_use]
    pub fn new(
        name: &str,
        ring: Key,
        key: Key,
        me: Author,
        secret: &Key,
        members: &[Member],
    ) -> Self {
        let mut stream = Self {
            room: Room::new(me),
            name: name.to_owned(),
            ring,
            tips: Vec::new(),
            asked: Vec::new(),
            brought: Vec::new(),
            me,
            key,
            secret: *secret,
            members: BTreeMap::new(),
            keys: BTreeMap::new(),
            cells: Cells::default(),
            leases: Vec::new(),
            kept: Kept::default(),
            owed: BTreeSet::new(),
            accounts: BTreeMap::new(),
            roots: BTreeMap::new(),
            stepping: None,
            overlay: Overlay::new(ring, &[]),
            witness: Witness::new(secret, &[]),
            links: BTreeMap::new(),
            routes: Routes::default(),
            heads: Heads::default(),
            deletes: BTreeMap::new(),
            places: BTreeMap::new(),
            withheld: BTreeSet::new(),
            carriers: BTreeMap::new(),
            out: Vec::new(),
            counts: Counts::default(),
            moved: Moved::default(),
            values: BTreeMap::new(),
            logged: BTreeMap::new(),
            offered: BTreeMap::new(),
            spent: BTreeSet::new(),
            rejections: BTreeMap::new(),
            told: BTreeMap::new(),
            claimants: BTreeMap::new(),
            claimed: BTreeMap::new(),
        };
        stream.seat(me, members);
        stream
    }

    /// The verified logs name `members` now, and this device `me` among them: the ring, the
    /// fingers and the witness's order follow them, a link to a device they no longer name refused,
    /// and the room order kept. A device the logs seat as a new author, as a re-add makes it, writes
    /// from turn 0 under it, its first frame naming its last as `prev` (docs/spec/sync/peers.yaml,
    /// Ranked).
    pub fn seat(&mut self, me: Author, members: &[Member]) {
        if self.me != me {
            self.me = me;
            self.room.restore(me);
        }
        let seats: Vec<Seat> = members
            .iter()
            .map(|member| Seat {
                root: member.root,
                admitted: member.admitted,
                devices: member.devices.iter().map(|device| device.key).collect(),
            })
            .collect();
        let roots: Vec<Key> = members.iter().map(|member| member.root).collect();
        self.members.clear();
        self.keys.clear();
        self.accounts.clear();
        self.roots.clear();
        for member in members {
            for device in &member.devices {
                self.members.insert(device.key, device.author);
                self.keys.insert(device.author, device.key);
                self.roots.insert(member.root, device.author.account);
                self.places.insert(member.root, device.author.account);
                self.accounts
                    .entry(device.author.account)
                    .or_default()
                    .push(device.key);
            }
        }
        self.overlay.seat(&seats);
        self.witness = Witness::new(&self.secret, &roots);
        self.stepping = None;
        let seated: BTreeSet<Author> = self.members.values().copied().collect();
        let verdicts: Vec<(Author, u32)> = self.rejections.keys().copied().collect();
        for key in verdicts {
            self.retire(key);
        }
        let gone: Vec<u32> = self
            .links
            .iter()
            .filter(|(_, far)| !seated.contains(&far.author))
            .map(|(link, _)| *link)
            .collect();
        for link in gone {
            self.links.remove(&link);
            self.heads.closed(link);
            self.out.push(Out::Refuse { link });
        }
    }

    pub fn effects(&mut self) -> std::vec::Drain<'_, Out> {
        self.out.drain(..)
    }

    #[must_use]
    pub const fn room(&self) -> &Room {
        &self.room
    }

    /// docs/spec/sync/peers.yaml, Forked: whether a proof this end holds convicts it, so it writes
    /// no room frame.
    #[must_use]
    pub fn silenced(&self) -> bool {
        self.room.convicts(self.me)
    }

    pub const fn order(&mut self) -> &mut Room {
        &mut self.room
    }

    /// docs/spec/sync/peers.yaml, Fingers: the finger links this end holds no link to, dialed.
    pub fn dial(&mut self) {
        let linked: BTreeSet<Author> = self.links.values().map(|far| far.author).collect();
        for key in self.overlay.links(&self.key) {
            if self
                .members
                .get(&key)
                .is_some_and(|author| !linked.contains(author) && !self.room.convicts(*author))
            {
                self.out.push(Out::Dial { key });
            }
        }
    }

    /// One of this end's own session events: the witness's next account, dialed where no link
    /// reaches it, its step ended at once where one does.
    pub fn event(&mut self) {
        let Some(root) = self.witness.event() else {
            return;
        };
        let Some(account) = self
            .roots
            .get(&root)
            .copied()
            .filter(|account| *account != self.me.account)
        else {
            self.witness.ended();
            return;
        };
        if self.links.values().any(|far| far.author.account == account) {
            self.witness.ended();
            return;
        }
        match self.accounts.get(&account).and_then(|keys| keys.first()) {
            Some(key) => {
                self.stepping = Some(account);
                self.out.push(Out::Dial { key: *key });
            }
            None => self.witness.ended(),
        }
    }

    /// A link to `key` opened: a member's, which hears this end's vector; any other key's refused.
    pub fn linked(&mut self, link: u32, key: &Key) {
        let Some(author) = self
            .members
            .get(key)
            .copied()
            .filter(|author| !self.room.convicts(*author))
        else {
            self.out.push(Out::Refuse { link });
            return;
        };
        self.links.insert(
            link,
            Far {
                author,
                takes: BTreeSet::new(),
                vector: BTreeMap::new(),
                proved: BTreeMap::new(),
                log: None,
                ahead: BTreeSet::new(),
                inbound: Inbound::default(),
            },
        );
        self.ended(author.account);
        if self.withheld.contains(&author.account) {
            self.counts.withheld += 1;
            return;
        }
        for lease in &self.leases {
            self.out.push(Out::Send {
                link,
                message: Box::new(Message::Lease {
                    lease: lease.clone(),
                }),
            });
        }
        let deletions: Vec<Deletion> = self
            .deletes
            .values()
            .map(|(_, deletion)| deletion.clone())
            .collect();
        for deletion in deletions {
            self.out.push(Out::Send {
                link,
                message: Box::new(Message::Delete { deletion }),
            });
        }
        self.out.push(Out::Send {
            link,
            message: Box::new(Message::Hello {
                vector: self
                    .room
                    .vector()
                    .into_iter()
                    .map(|(author, turn)| {
                        let chain = self.room.chained(author, turn).unwrap_or_default();
                        (author, turn, chain)
                    })
                    .collect(),
                log: (self.room.successions(), self.room.length()),
            }),
        });
        let me = self.me;
        let shown: Vec<(Author, u32)> = self
            .room
            .shown()
            .filter(|(author, _)| *author != me)
            .collect();
        for page in shown.chunks(value::Limits::ARRAY_ITEMS) {
            self.out.push(Out::Send {
                link,
                message: Box::new(Message::Undecided {
                    records: page.to_vec(),
                }),
            });
        }
        self.tell(link, false);
    }

    /// docs/spec/sync/peers.yaml, Room, Keyrings: of `tips`, what this end holds of each keyring,
    /// the room's audience's, told to every link where it moved.
    pub fn keyrings(&mut self, tips: &[Tip]) {
        let tips: Vec<Tip> = tips
            .iter()
            .filter(|tip| tip.root == self.ring)
            .copied()
            .collect();
        if tips == self.tips {
            return;
        }
        self.tips = tips;
        let links: Vec<u32> = self.links.keys().copied().collect();
        for link in links {
            self.tell(link, false);
        }
    }

    /// docs/spec/sync/peers.yaml, Keyrings: this end's tips to `link`, `reply` when they answer
    /// the far end's, which answers them with records alone. A link to an account a delete or
    /// `Remove` this end holds removed hears nothing of the keyring.
    pub fn tell(&mut self, link: u32, reply: bool) {
        if (self.tips.is_empty() && !reply) || !self.reaches(link) {
            return;
        }
        self.counts.tips += 1;
        self.out.push(Out::Send {
            link,
            message: Box::new(Message::Tips {
                tips: self.tips.clone(),
                reply,
            }),
        });
    }

    /// docs/spec/sync/peers.yaml, Room, Keyrings: the audience's key records the far end of `link`
    /// lacks: its log entries and sender records, never a wrap, which is to this end's own
    /// account, and the sender ranges this end answers it with.
    pub fn keys(&mut self, link: u32, records: Vec<Records>) {
        let records: Vec<Records> = records
            .into_iter()
            .filter(|records| records.root == self.ring)
            .map(|records| Records {
                wrap: None,
                ..records
            })
            .filter(|records| {
                !records.entries.is_empty()
                    || !records.senders.is_empty()
                    || !records.ranges.is_empty()
            })
            .collect();
        if records.is_empty() || !self.reaches(link) {
            return;
        }
        self.counts.keys += records.len() as u64;
        self.out.push(Out::Send {
            link,
            message: Box::new(Message::Keys { records }),
        });
    }

    /// The tips links told and the key records each link brought since this was last asked, for
    /// the host's one verifier to answer and take as the deployment's answers of the same reads
    /// (docs/spec/sync/keys.yaml, Held): never trusted by the link that carried them.
    pub fn asked(&mut self) -> (Vec<Told>, Vec<(u32, Records)>) {
        (
            std::mem::take(&mut self.asked),
            std::mem::take(&mut self.brought),
        )
    }

    /// docs/spec/sync/peers.yaml, Room: a link's tips of the room's audience keyring, which show
    /// how far the far end's log reaches, releasing the frames held back from it there.
    fn told(&mut self, link: u32, tips: Vec<Tip>, reply: bool, lease: &dyn Lease) {
        let tips: Vec<Tip> = tips
            .into_iter()
            .filter(|tip| tip.root == self.ring)
            .collect();
        let successions = self.room.successions();
        if let Some(length) = tips.iter().map(|tip| tip.length).max()
            && let Some(far) = self.links.get_mut(&link)
        {
            let length = u32::try_from(length).unwrap_or(u32::MAX);
            far.log = far.log.max(Some((successions, length)));
            self.release(link, lease);
        }
        if !tips.is_empty() {
            self.asked.push((link, tips, reply));
        }
    }

    /// The frames held back from `link` that the log its far end showed now reaches, streamed in
    /// anchor order, so each author's in turn order.
    fn release(&mut self, link: u32, lease: &dyn Lease) {
        let Some(far) = self.links.get_mut(&link) else {
            return;
        };
        let Some((successions, length)) = far.log else {
            return;
        };
        let past =
            far.ahead
                .split_off(&(successions, length.saturating_add(1), Author::default(), 0));
        let reached = std::mem::replace(&mut far.ahead, past);
        for (_, _, author, turn) in reached {
            if let Some(frame) = self.room.frame(author, turn) {
                self.cross(link, &frame, lease);
            }
        }
    }

    fn brought(&mut self, link: u32, records: Vec<Records>) {
        let ring = self.ring;
        self.brought.extend(
            records
                .into_iter()
                .filter(|records| records.root == ring)
                .map(|records| {
                    (
                        link,
                        Records {
                            wrap: None,
                            ..records
                        },
                    )
                }),
        );
    }

    fn reaches(&self, link: u32) -> bool {
        self.links
            .get(&link)
            .is_some_and(|far| !self.withheld.contains(&far.author.account))
    }

    /// The link ended: a witness step over it ends with it.
    pub fn unlinked(&mut self, link: u32) {
        if let Some(far) = self.links.remove(&link) {
            self.ended(far.author.account);
        }
        self.heads.closed(link);
    }

    fn ended(&mut self, account: u32) {
        if self.stepping == Some(account) {
            self.stepping = None;
            self.witness.ended();
        }
    }

    /// docs/spec/sync/keys.yaml, Added: this end's own run deleted the membership row of the
    /// account `root` at the audience log's length `at`: the delete, signed by `sign` (the device
    /// key's signature of a digest), withholds every frame from that account at once and rides
    /// every frame this end writes until the log orders the `Remove`.
    pub fn deleted(&mut self, root: &Key, at: u32, sign: &mut dyn FnMut(&Digest) -> [u8; 64]) {
        let held = self
            .roots
            .get(root)
            .is_some_and(|account| self.deletes.values().any(|(removed, _)| removed == account));
        if held {
            return;
        }
        let statement = Deletion::statement(&self.name, root, at, self.me);
        let deletion = Deletion {
            root: *root,
            at,
            remover: self.me,
            signature: sign(&statement),
        };
        self.delete(&deletion);
    }

    /// docs/spec/sync/peers.yaml, Room: a membership delete in its signed form, this end's own or
    /// a link's, held where its remover is a device the room's logs seat, its signature that
    /// device key's, and its account one the logs seat that no delete held here removes yet; it
    /// withholds every frame from that account at once and streams on to every link. Answers
    /// whether it was held: a delete that fails a check is never held, so no member makes an end
    /// withhold an account by its word alone.
    pub fn delete(&mut self, deletion: &Deletion) -> bool {
        let statement = match self.held(deletion) {
            Deleted::Refused => return false,
            Deleted::Held => return true,
            Deleted::New(statement) => statement,
        };
        self.kept.delete(
            statement,
            Wired::Message(Message::Delete {
                deletion: deletion.clone(),
            })
            .encode(),
        );
        let links: Vec<u32> = self.links.keys().copied().collect();
        for link in links {
            if self
                .links
                .get(&link)
                .is_some_and(|far| self.withheld.contains(&far.author.account))
            {
                continue;
            }
            self.out.push(Out::Send {
                link,
                message: Box::new(Message::Delete {
                    deletion: deletion.clone(),
                }),
            });
        }
        true
    }

    /// docs/spec/sync/peers.yaml, Room: `deletion` checked as [`Self::delete`] checks it and held,
    /// withholding its account at once.
    fn held(&mut self, deletion: &Deletion) -> Deleted {
        let statement =
            Deletion::statement(&self.name, &deletion.root, deletion.at, deletion.remover);
        let Some(account) = self.roots.get(&deletion.root).copied() else {
            return Deleted::Refused;
        };
        let signed = self
            .keys
            .get(&deletion.remover)
            .is_some_and(|key| seal::roomed_by(key, &statement, &deletion.signature));
        if !signed {
            self.counts.forged += 1;
            return Deleted::Refused;
        }
        if self.deletes.values().any(|(held, _)| *held == account) {
            return Deleted::Held;
        }
        self.deletes.insert(statement, (account, deletion.clone()));
        self.withheld.insert(account);
        self.silence(account);
        Deleted::New(statement)
    }

    /// The heads queued for `account`'s links are dropped: the next acknowledgement would send them
    /// to an account every frame is withheld from.
    fn silence(&mut self, account: u32) {
        for (link, far) in &self.links {
            if far.author.account == account {
                self.heads.closed(*link);
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Room: this end holds a membership delete of `account` whose
    /// digest no frame brought it: every frame is withheld from that account at once.
    pub fn withhold(&mut self, account: u32) {
        if self.withheld.insert(account) {
            self.silence(account);
        }
    }

    /// docs/spec/sync/peers.yaml, Room: the audience log ordered the `Remove` of `account`.
    pub fn removed(&mut self, account: u32) {
        self.room.remove(account);
        self.withheld.insert(account);
        let ordered: Vec<[u8; 32]> = self
            .deletes
            .iter()
            .filter(|(_, (removed, _))| *removed == account)
            .map(|(digest, _)| *digest)
            .collect();
        for digest in ordered {
            self.deletes.remove(&digest);
            self.carriers.remove(&digest);
            self.kept.undelete(&digest);
        }
        self.silence(account);
    }

    /// docs/spec/sync/peers.yaml, Room: the audience log ordered the `Remove` of the account
    /// `root`, which decides its devices' undecided frames at the place the logs seated it.
    /// Answers whether the logs ever seated it here.
    pub fn removed_root(&mut self, root: &Key) -> bool {
        match self.places.get(root).copied() {
            Some(account) => {
                self.removed(account);
                true
            }
            None => false,
        }
    }

    /// This end's own write, built in the commit of its write, carrying every delete it holds
    /// unordered, then sent behind its burst's fence to every link that takes its author; none
    /// once a proof this end holds convicts it (docs/spec/sync/peers.yaml, Forked).
    pub fn write(
        &mut self,
        writes: Vec<Write>,
        body: [u8; 32],
        principal: Principal,
        sign: &mut Sign<'_>,
        lease: &dyn Lease,
    ) -> Option<Frame> {
        if self.silenced() {
            return None;
        }
        let deletes: Vec<[u8; 32]> = self.deletes.keys().copied().collect();
        let frame = self.room.write(
            writes,
            body,
            (principal.writer, principal.counter),
            deletes,
            sign,
        );
        self.owe(principal);
        self.sent(&frame, lease);
        Some(frame)
    }

    /// This device's own record `principal`, framed here, is owed its answer.
    fn owe(&mut self, principal: Principal) {
        if principal != Principal::default() {
            self.owed.insert((principal.writer, principal.counter));
        }
    }

    /// docs/spec/sync/peers.yaml, Released: of this device's own records, those queued whose answer
    /// has not come, as a reopen finds its queue: the frames this room kept of any other are free
    /// to go once decided.
    pub fn owing(&mut self, queued: &mut dyn Iterator<Item = Principal>) {
        self.owed = queued
            .map(|principal| (principal.writer, principal.counter))
            .collect();
    }

    /// docs/spec/sync/peers.yaml, Released: the deployment answered this device's own record
    /// `principal`, applied or rejected: its frame no longer waits on a verdict.
    pub fn answered(&mut self, principal: Principal) {
        if self.owed.remove(&(principal.writer, principal.counter)) {
            self.room.answered(&principal.writer, principal.counter);
        }
    }

    /// This end's own frame, written: kept, and crossed to every link.
    fn sent(&mut self, frame: &Frame, lease: &dyn Lease) {
        self.keep(frame);
        self.carry(&frame.header);
        let links: Vec<u32> = self.links.keys().copied().collect();
        for link in links {
            self.cross(link, frame, lease);
        }
    }

    /// `writes` of the frame `header` heads by their cells' names, as its author signed them: each
    /// with the motion it made, and an arrival's writes of its row stating no epoch.
    fn spoken(&self, header: &Header, writes: &[Write]) -> Vec<Named> {
        let mut named: Vec<Named> = Vec::with_capacity(writes.len());
        let values = self.values.get(&(header.author, header.turn));
        for (op, write) in writes.iter().enumerate() {
            let Some(mut name) = self.cells.name(write) else {
                continue;
            };
            name.value = values.and_then(|values| values.get(op)).cloned().flatten();
            if let Some(motion) = self
                .moved
                .motions
                .get(&(header.author, header.turn, write.cell))
            {
                name.motion = *motion;
            }
            named.push(name);
        }
        let arrived: BTreeSet<(String, String)> = named
            .iter()
            .filter(|name| matches!(name.motion, Motion::Arrive(_)))
            .map(|name| (name.table.clone(), name.row.clone()))
            .collect();
        if !arrived.is_empty() {
            for name in &mut named {
                if arrived.contains(&(name.table.clone(), name.row.clone())) {
                    name.epoch = None;
                }
            }
        }
        named
    }

    fn carry(&mut self, header: &Header) {
        for digest in &header.deletes {
            if self.deletes.contains_key(digest) {
                self.carriers
                    .entry(*digest)
                    .or_default()
                    .insert(header.author);
            }
        }
    }

    /// `frame` to `link`'s far end: nothing to an account this end withholds from, held back while
    /// it is anchored past the log the far end showed (docs/spec/sync/peers.yaml, Room), else the
    /// body within the far end's lease and the header alone outside it; an own frame first behind
    /// the fence of its burst.
    fn cross(&mut self, link: u32, frame: &Frame, lease: &dyn Lease) {
        let Some(far) = self.links.get_mut(&link) else {
            return;
        };
        if self.withheld.contains(&far.author.account) {
            self.counts.withheld += 1;
            return;
        }
        let header = &frame.header;
        let anchor = (header.era.successions, header.anchor);
        if far.log.is_none_or(|log| anchor > log) {
            far.ahead
                .insert((anchor.0, anchor.1, header.author, header.turn));
            self.counts.ahead += 1;
            return;
        }
        let account = far.author.account;
        self.held_by(link, frame.header.author, frame.header.turn);
        if self.room.send(frame.header.author, frame.header.turn) {
            self.out.push(Out::Fence);
        }
        let named = self.spoken(&frame.header, &frame.writes);
        let bodied = self.room.bodied(frame.header.author, frame.header.turn);
        let writes = if bodied
            && !self.void(account, &frame.header, &named, lease)
            && lease.covers(account, &named)
        {
            self.counts.bodies += 1;
            Some(frame.writes.clone())
        } else {
            self.counts.headers += 1;
            None
        };
        self.out.push(Out::Send {
            link,
            message: Box::new(Message::Frame {
                header: frame.header.clone(),
                signature: frame.signature,
                writes,
            }),
        });
    }

    /// docs/spec/sync/peers.yaml, Projected: whether `account`'s lease is void for the frame
    /// `header` writing `named`: another undecided frame this end holds placed on one of its rows
    /// writes a field the lease read there, so the answer it names may no longer be the member's,
    /// its access perhaps revoked by that write. A void lease waits for a newer answer.
    fn void(&self, account: u32, header: &Header, named: &[Named], lease: &dyn Lease) -> bool {
        let rows: BTreeSet<(&str, &str, Option<Epoch>)> = named
            .iter()
            .map(|write| (write.table.as_str(), write.row.as_str(), write.epoch))
            .collect();
        rows.into_iter().any(|(table, row, epoch)| {
            self.named_cells(table, row, epoch)
                .any(|(field, cell, own)| {
                    let top = if own {
                        field.split_once('.').map_or(field.as_str(), |(top, _)| top)
                    } else {
                        field.as_str()
                    };
                    lease.read(account, table, row, top)
                        && self.room.other(cell, header.author, header.turn)
                })
        })
    }

    /// A frame another end sent or relayed, over `link` or from the deployment's lane: placed,
    /// then streamed to the links that take its author and headed to the others; a fork it proves
    /// sent round (docs/spec/sync/peers.yaml, Forked).
    pub fn take(&mut self, link: Option<u32>, frame: &Frame, lease: &dyn Lease) -> Taken {
        let taken = self.taking(link, frame, lease);
        self.proving();
        taken
    }

    fn taking(&mut self, link: Option<u32>, frame: &Frame, lease: &dyn Lease) -> Taken {
        self.counts.taken += 1;
        let taken = self.room.take(frame);
        let header = &frame.header;
        if let Some(link) = link {
            self.held_by(link, header.author, header.turn);
        }
        self.verdicted(header.author, header.turn);
        if taken == Taken::Placed && self.room.live(header.author, header.turn) {
            self.ask(link, header.author, header.turn);
        }
        match taken {
            Taken::Placed | Taken::Waits => self.keep(frame),
            Taken::Held | Taken::Headed => return taken,
            Taken::Convicted => {
                self.keep(frame);
                self.counts.refused += 1;
                return taken;
            }
            Taken::Split => {
                self.counts.refused += 1;
                return taken;
            }
        }
        self.carry(header);
        if !self.room.relays(header) {
            return taken;
        }
        let author = packed(header.author);
        if let Some(link) = link
            && self
                .routes
                .route(author)
                .is_none_or(|route| route.via.is_none())
        {
            self.routes.chose(author, Some(link));
        }
        self.routes.placed(author, header.turn);
        let others: Vec<u32> = self
            .links
            .keys()
            .copied()
            .filter(|other| Some(*other) != link)
            .collect();
        for other in others {
            let Some(far) = self.links.get(&other) else {
                continue;
            };
            if self.withheld.contains(&far.author.account) {
                self.counts.withheld += 1;
                continue;
            }
            if far.takes.contains(&header.author) {
                self.cross(other, frame, lease);
            } else if let Some(heads) = self.heads.durable(
                other,
                Head {
                    author,
                    turn: header.turn,
                },
            ) {
                self.counts.heads += 1;
                self.out.push(Out::Send {
                    link: other,
                    message: Box::new(Message::Heads { heads }),
                });
            }
        }
        taken
    }

    /// docs/spec/sync/peers.yaml, Projected: a frame whose body this end's lease did not cover, its
    /// signed header alone: kept for the body that a later take brings, placing nothing and
    /// waited on by nothing, and streamed on as a header to the links that take its author.
    fn headed(&mut self, header: &Header, signature: [u8; 64], lease: &dyn Lease) {
        self.counts.headers += 1;
        let taken = self.room.take_header(header, signature);
        self.verdicted(header.author, header.turn);
        if matches!(taken, Taken::Headed | Taken::Convicted) {
            self.kept.frame(
                (header.author, header.turn),
                Wired::Frame {
                    header: header.clone(),
                    signature,
                    writes: None,
                }
                .encode(),
            );
        }
        if taken != Taken::Headed {
            if matches!(taken, Taken::Convicted | Taken::Split) {
                self.counts.refused += 1;
            }
            return;
        }
        self.carry(header);
        if !self.room.relays(header) {
            return;
        }
        let frame = Frame {
            header: header.clone(),
            signature,
            writes: Vec::new(),
        };
        let takers: Vec<u32> = self
            .links
            .iter()
            .filter(|(_, far)| far.takes.contains(&header.author))
            .map(|(link, _)| *link)
            .collect();
        for link in takers {
            self.cross(link, &frame, lease);
        }
    }

    /// A message over `link`; a fork it proves sent round (docs/spec/sync/peers.yaml, Forked).
    pub fn received(&mut self, link: u32, message: Message, lease: &dyn Lease) {
        if !self.links.contains_key(&link) {
            return;
        }
        self.message(link, message, lease);
        self.proving();
    }

    fn message(&mut self, link: u32, message: Message, lease: &dyn Lease) {
        match message {
            Message::Hello { vector, log } => self.hello(link, vector, log, lease),
            Message::Chain { headers } => self.compare(link, headers),
            Message::Undecided { records } => self.undecided(link, records),
            Message::Rejected {
                author,
                turn,
                signature,
            } => self.heard(link, author, turn, signature),
            Message::Delete { deletion } => {
                if !self.delete(&deletion) {
                    self.counts.refused += 1;
                }
            }
            Message::Frame {
                header,
                signature,
                writes,
            } => {
                if let Some(writes) = writes {
                    let frame = Frame {
                        header,
                        signature,
                        writes,
                    };
                    self.taking(Some(link), &frame, lease);
                } else {
                    self.headed(&header, signature, lease);
                }
            }
            Message::Tips { tips, reply } => self.told(link, tips, reply, lease),
            Message::Keys { records } => self.brought(link, records),
            Message::Lease { lease } => {
                if let Some(far) = self.links.get(&link) {
                    let account = far.author.account;
                    if let Some(leased) =
                        Leased::decode(&lease).filter(|leased| leased.room == self.name)
                    {
                        self.out.push(Out::Leased {
                            account,
                            lease: Box::new(leased),
                        });
                    } else {
                        self.counts.forged += 1;
                        self.out.push(Out::Fault { link });
                    }
                }
            }
            Message::Proof { proof } => {
                let (first, second) = (&proof.first, &proof.second);
                if proof.cut().is_some()
                    && self.signed(&first.0, &first.1)
                    && self.signed(&second.0, &second.1)
                {
                    if self.room.prove(*proof) {
                        self.counts.proofs += 1;
                    }
                } else {
                    self.counts.forged += 1;
                    self.out.push(Out::Fault { link });
                }
            }
            Message::Heads { heads } => {
                for head in heads {
                    if let Some(moved) = self.routes.heard(link, head) {
                        self.out.push(Out::Send {
                            link: moved.link,
                            message: Box::new(Message::Take {
                                author: unpacked(moved.author),
                                from: moved.from,
                            }),
                        });
                    }
                }
                self.out.push(Out::Send {
                    link,
                    message: Box::new(Message::Acked),
                });
            }
            Message::Acked => {
                if let Some(heads) = self.heads.acked(link) {
                    self.out.push(Out::Send {
                        link,
                        message: Box::new(Message::Heads { heads }),
                    });
                }
            }
            Message::Take { author, from } => {
                if let Some(far) = self.links.get_mut(&link) {
                    far.takes.insert(author);
                }
                for frame in self.room.chain(author, from) {
                    self.cross(link, &frame, lease);
                }
            }
        }
    }

    /// A link's `hello`: the frames its vector shows it lacks, streamed, and the vector kept for its
    /// `Undecided` (docs/spec/sync/peers.yaml, Link, Released).
    ///
    /// docs/spec/sync/peers.yaml, Forked: where this end holds an author's turn the far end named,
    /// its chain there is compared with the far end's, and a difference answered with the headers
    /// this end holds of that chain up to the turn; a proof this end holds of an author the vector
    /// names is sent, once on the link.
    ///
    /// docs/spec/sync/peers.yaml, Room: the frames anchored past the log the far end holds are held
    /// back until its tips show that log reaching them, so the entries they stand on cross first
    /// and no honest frame waits there.
    fn hello(
        &mut self,
        link: u32,
        vector: Vec<(Author, u32, [u8; 32])>,
        log: (u32, u32),
        lease: &dyn Lease,
    ) {
        let held: BTreeMap<Author, u32> = vector
            .iter()
            .map(|(author, turn, _)| (*author, *turn))
            .collect();
        if let Some(far) = self.links.get_mut(&link) {
            far.log = far.log.max(Some(log));
            far.ahead.clear();
        }
        let lacked = self.room.lacks(&held);
        if let Some(far) = self.links.get_mut(&link) {
            far.vector = held;
        }
        for frame in lacked {
            self.cross(link, &frame, lease);
        }
        self.verdicts(link);
        for (author, turn, chain) in vector {
            if self
                .room
                .chained(author, turn)
                .is_some_and(|held| held != chain)
            {
                let headers = self.room.headers(author, turn);
                for page in headers.chunks(value::Limits::ARRAY_ITEMS) {
                    self.out.push(Out::Send {
                        link,
                        message: Box::new(Message::Chain {
                            headers: page.to_vec(),
                        }),
                    });
                }
            }
            self.prove(link, author);
        }
    }

    /// docs/spec/sync/peers.yaml, Forked: a link's chain exchange, each header verified under its
    /// author's key and checked against the frames this end holds; one that does not verify is
    /// forged and faults the link.
    fn compare(&mut self, link: u32, headers: Vec<(Header, [u8; 64])>) {
        for (header, signature) in headers {
            if !self.signed(&header, &signature) {
                self.counts.forged += 1;
                self.out.push(Out::Fault { link });
                return;
            }
            if self.room.check(&header, signature) {
                self.counts.proofs += 1;
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Forked: the proof this end holds against `author`, sent on `link`
    /// unless a proof of that cut or a lower one went on it already.
    fn prove(&mut self, link: u32, author: Author) {
        if !self.keys.contains_key(&author) {
            return;
        }
        let Some(proof) = self.room.proof(author) else {
            return;
        };
        let Some((_, cut)) = proof.cut() else {
            return;
        };
        let Some(far) = self.links.get_mut(&link) else {
            return;
        };
        if far.proved.get(&author).is_some_and(|sent| *sent <= cut) {
            return;
        }
        far.proved.insert(author, cut);
        self.out.push(Out::Send {
            link,
            message: Box::new(Message::Proof {
                proof: Box::new(proof.clone()),
            }),
        });
    }

    /// docs/spec/sync/peers.yaml, Forked: each proof the room order took since this last ran, kept
    /// for the store and sent once on every link; the links of a device it convicts, other than
    /// this end's own, then refused, the proof against it sent first, so it is no member here,
    /// Fingers routes around it, and it holds the proof against itself.
    fn proving(&mut self) {
        let proved = self.room.proved();
        for author in proved {
            if let Some(proof) = self.room.proof(author) {
                let entry = Wired::Message(Message::Proof {
                    proof: Box::new(proof.clone()),
                })
                .encode();
                self.kept.proof(author, entry);
            }
            let links: Vec<u32> = self.links.keys().copied().collect();
            for link in links {
                let convicted = author != self.me
                    && self
                        .links
                        .get(&link)
                        .is_some_and(|far| far.author == author);
                self.prove(link, author);
                if convicted {
                    self.links.remove(&link);
                    self.heads.closed(link);
                    self.out.push(Out::Refuse { link });
                }
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Released: a link's `Undecided`, the records its far end shows,
    /// answered with the verdict this end holds of each, one page at most.
    fn undecided(&mut self, link: u32, mut records: Vec<(Author, u32)>) {
        if !self.links.contains_key(&link) {
            return;
        }
        records.truncate(value::Limits::ARRAY_ITEMS);
        for (author, turn) in records {
            self.held_by(link, author, turn);
            if self.rejections.contains_key(&(author, turn)) {
                self.counts.answered += 1;
                self.verdict(link, author, turn);
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Released: each verdict this end holds of a frame `link`'s far end
    /// holds, sent once to its device, so a member away while it went round holds it at its next
    /// link and the verdict can retire.
    fn verdicts(&mut self, link: u32) {
        let Some(far) = self.links.get(&link) else {
            return;
        };
        let owed: Vec<(Author, u32)> = self
            .rejections
            .keys()
            .filter(|(author, turn)| {
                far.vector.get(author).is_some_and(|held| turn < held)
                    && !self
                        .told
                        .get(&(*author, *turn))
                        .is_some_and(|told| told.contains(&far.author))
            })
            .copied()
            .collect();
        for (author, turn) in owed {
            self.verdict(link, author, turn);
        }
    }

    /// The verdict of `author`'s frame at `turn` sent on `link`, its far end's device told.
    fn verdict(&mut self, link: u32, author: Author, turn: u32) {
        let Some(signature) = self.rejections.get(&(author, turn)).copied() else {
            return;
        };
        let Some(far) = self.links.get(&link) else {
            return;
        };
        if self.withheld.contains(&far.author.account) {
            return;
        }
        let device = far.author;
        self.out.push(Out::Send {
            link,
            message: Box::new(Message::Rejected {
                author,
                turn,
                signature,
            }),
        });
        self.told.entry((author, turn)).or_default().insert(device);
        self.retire((author, turn));
    }

    /// `link`'s far end holds `author`'s frame at `turn`: it sent it, asked of it, or was sent it.
    fn held_by(&mut self, link: u32, author: Author, turn: u32) {
        if let Some(far) = self.links.get_mut(&link) {
            let held = far.vector.entry(author).or_default();
            *held = (*held).max(turn.saturating_add(1));
        }
    }

    /// docs/spec/sync/peers.yaml, Released: a frame taken of which this end holds a verdict,
    /// pruned since or taken again, is decided by it again.
    fn verdicted(&mut self, author: Author, turn: u32) {
        if self.rejections.contains_key(&(author, turn)) && self.room.header(author, turn).is_some()
        {
            self.room.reject(author, turn);
        }
    }

    /// docs/spec/sync/peers.yaml, Released: a foreign frame placed here asked of every other link
    /// whose far end holds it, so a verdict that went round before this end held the frame comes
    /// now.
    fn ask(&mut self, from: Option<u32>, author: Author, turn: u32) {
        if author == self.me {
            return;
        }
        let links: Vec<u32> = self
            .links
            .iter()
            .filter(|(link, far)| {
                Some(**link) != from
                    && !self.withheld.contains(&far.author.account)
                    && far.vector.get(&author).is_some_and(|held| turn < *held)
            })
            .map(|(link, _)| *link)
            .collect();
        for link in links {
            self.out.push(Out::Send {
                link,
                message: Box::new(Message::Undecided {
                    records: vec![(author, turn)],
                }),
            });
        }
    }

    /// docs/spec/sync/peers.yaml, Released: a verdict whose frame this end let go retires once
    /// every device the logs seat, its frame's author and this end aside, was told it.
    fn retire(&mut self, key: (Author, u32)) {
        if !self.rejections.contains_key(&key) || self.room.header(key.0, key.1).is_some() {
            return;
        }
        let me = self.me;
        let told = self.told.get(&key);
        let owed = self.keys.keys().any(|device| {
            *device != me && *device != key.0 && !told.is_some_and(|told| told.contains(device))
        });
        if owed {
            return;
        }
        self.rejections.remove(&key);
        self.told.remove(&key);
        self.kept.unverdict(key);
    }

    /// docs/spec/sync/peers.yaml, Released: the verdicts this end holds, of frames it holds and of
    /// frames pruned while a seated device may not hold them.
    #[must_use]
    pub fn rejections(&self) -> usize {
        self.rejections.len()
    }

    /// docs/spec/sync/peers.yaml, Released, Signed: a `rejected` a link brought, taken only as its
    /// author's account's: signed, of the frame this end holds, by a device key the room's logs
    /// seat under the author's account, the author's own or, for a restored device's
    /// predecessor, its successor's (docs/spec/sync/keys.yaml, Slot); one of a frame this end
    /// does not hold is dropped, and one of this device's own records is not taken, for its own
    /// deployment's answer alone decides it. A signature that does not verify is forged and
    /// faults the link.
    fn heard(&mut self, link: u32, author: Author, turn: u32, signature: [u8; 64]) {
        if author == self.me {
            return;
        }
        let Some((header, _)) = self.room.header(author, turn) else {
            if self.rejections.contains_key(&(author, turn)) {
                self.told_by(link, author, turn);
            } else {
                self.counts.dropped += 1;
            }
            return;
        };
        let said = statement(&header.digest);
        let vouched = self
            .accounts
            .get(&author.account)
            .is_some_and(|keys| keys.iter().any(|key| seal::said_by(key, &said, &signature)));
        if !vouched {
            self.counts.forged += 1;
            self.out.push(Out::Fault { link });
            return;
        }
        self.decide(Some(link), author, turn, signature);
    }

    /// docs/spec/sync/peers.yaml, Released: `author`'s `rejected` of its frame at `turn`, which this
    /// end holds (with its body, its header alone, or waiting on its anchor), signed by its device
    /// key: its writes leave every cell, so a decided frame never places again, offline or online;
    /// the verdict is kept beside the frame in the store, and goes round once, to every link but
    /// `from` this end does not withhold from. Whether it was new here.
    pub fn decide(
        &mut self,
        from: Option<u32>,
        author: Author,
        turn: u32,
        signature: [u8; 64],
    ) -> bool {
        if let Some(from) = from {
            self.told_by(from, author, turn);
        }
        if self.rejections.contains_key(&(author, turn)) || self.room.header(author, turn).is_none()
        {
            return false;
        }
        self.counts.verdicts += 1;
        self.rejections.insert((author, turn), signature);
        self.room.reject(author, turn);
        let message = Message::Rejected {
            author,
            turn,
            signature,
        };
        self.kept
            .verdict((author, turn), Wired::Message(message.clone()).encode());
        let links: Vec<u32> = self
            .links
            .iter()
            .filter(|(link, far)| {
                Some(**link) != from && !self.withheld.contains(&far.author.account)
            })
            .map(|(link, _)| *link)
            .collect();
        for link in links {
            let device = self.links.get(&link).and_then(|far| {
                far.vector
                    .get(&author)
                    .is_some_and(|held| turn < *held)
                    .then_some(far.author)
            });
            if let Some(device) = device {
                self.told.entry((author, turn)).or_default().insert(device);
            }
            self.out.push(Out::Send {
                link,
                message: Box::new(message.clone()),
            });
        }
        true
    }

    /// `link`'s far end sent the verdict of `author`'s frame at `turn`: its device holds it.
    fn told_by(&mut self, link: u32, author: Author, turn: u32) {
        if let Some(far) = self.links.get(&link) {
            let device = far.author;
            self.told.entry((author, turn)).or_default().insert(device);
        }
        self.retire((author, turn));
    }

    /// docs/spec/sync/peers.yaml, Released: this device's deployment answered its own record
    /// `principal` rejected. The frame of it this end holds, which this device or its predecessor
    /// wrote under its account (docs/spec/sync/keys.yaml, Slot), is decided, the device key
    /// signing the verdict that goes round.
    pub fn rejected(&mut self, principal: Principal, sign: &mut dyn FnMut(&[u8]) -> [u8; 64]) {
        let Some((header, _)) = self.room.principal(&principal.writer, principal.counter) else {
            return;
        };
        let (author, turn) = (header.author, header.turn);
        let signature = sign(&statement(&header.digest));
        self.decide(None, author, turn, signature);
        self.answered(principal);
    }

    /// A frame's named writes numbered here, each in the epoch it states, and the values they set
    /// kept for the renders and relays that read them.
    fn admit(&mut self, header: &Header, named: &[Named]) -> Vec<Write> {
        if named.iter().any(|write| write.value.is_some()) {
            self.values.insert(
                (header.author, header.turn),
                named.iter().map(|write| write.value.clone()).collect(),
            );
        }
        self.moved.admit(&mut self.cells, self.me, header, named)
    }

    /// docs/spec/sync/peers.yaml, Released, Departed: what this room shows at the cells of each
    /// row whose render moved since this was last asked, and of each row of `again`, by the id
    /// each frame names it by: the row withheld where a departure stands in its epoch or two
    /// arrivals hold it out; else its own cell a standing insert or delete, or nothing; each plain
    /// field the value of the write standing there, whoever wrote it, or nothing; and each
    /// collaborative field the field-log rows other accounts' records stand placed with there, or a
    /// count the sum the standing records add (Ranked). A row `switched` answers for, whose answer
    /// landed online, shows this device's own undecided writes alone.
    pub fn shown(
        &mut self,
        again: &BTreeSet<(String, String)>,
        switched: &dyn Fn(&str, &str) -> bool,
    ) -> Vec<Rendered> {
        let mut rows: BTreeSet<(String, String)> = again.clone();
        for cell in self.room.changed() {
            if let Some((table, row, ..)) = usize::try_from(cell)
                .ok()
                .and_then(|cell| self.cells.names.get(cell))
            {
                rows.insert((table.clone(), row.clone()));
            }
        }
        rows.into_iter()
            .map(|(table, row)| {
                let cells = self.row_shown(&table, &row, switched(&table, &row));
                (table, row, cells)
            })
            .collect()
    }

    fn row_shown(
        &mut self,
        table: &str,
        row: &str,
        switched: bool,
    ) -> Vec<(String, storage::room::Shown)> {
        use storage::room::Shown;
        let (presence, epoch) = self.stands(table, row);
        if !matches!(presence, Presence::Here(_)) {
            let shown = if switched {
                Shown::Landed
            } else {
                Shown::Withheld
            };
            return vec![(String::new(), shown)];
        }
        let me = self.me;
        let mut shown = Vec::new();
        let cells: Vec<(String, u32, bool)> = self.named_cells(table, row, epoch).collect();
        for (field, cell, own) in cells {
            if own {
                let at = self.field_shown(cell, switched);
                shown.push((field, at));
                continue;
            }
            let standing = if switched {
                self.room.standing(cell, &|author| author == me)
            } else {
                self.room.render(cell).standing
            };
            let at = match standing {
                None => Shown::Landed,
                Some((author, turn, op)) => {
                    let moved = self
                        .moved
                        .motions
                        .get(&(author, turn, cell))
                        .is_some_and(|motion| *motion != Motion::Stay);
                    let value = self.payload(author, turn, op).cloned();
                    match (field.is_empty(), moved, value) {
                        (true, true, _) => Shown::Landed,
                        (true, false, Some(image)) => Shown::Value(Some(image)),
                        (true, false, None) => Shown::Deleted,
                        (false, _, value) => Shown::Value(value),
                    }
                }
            };
            shown.push((field, at));
        }
        shown
    }

    /// A collaborative field's cell: the field-log rows of other accounts' writes placed there
    /// since its last render, folded together whatever their rank (fields/conflicts.yaml,
    /// Siblings), the store keeping those it offered before (Released); with the rows its last
    /// render offered that a verdict, a `Remove` or a conviction took back since; or,
    /// where none carries a row, the sum every standing write adds over the landed count
    /// (Exact). A field-log row of this end's own account is the store's already. A held field's
    /// cell, where its writes carry held records: the records every other device's writes placed
    /// there carry since its last render, this device's own account's other devices' among them,
    /// for a room row's writes place from room frames alone, each with its frame's room rank, the
    /// store keeping those it took before in the field it reopens them with; and the records of
    /// the writes its last render offered that left since: those a landing's marks decided or held
    /// out of a row an answer `switched`, which folds only this device's own (Released), apart
    /// from those a verdict, a removal or a cut took back, which no chunks will hold. A record
    /// carries its writer's dictionary index where its author's view held one (Indexed). Each
    /// render reads the writes placed at the cell or taken out of it since its last
    /// ([`storage::room::Room::since`]), never every write standing there.
    fn field_shown(&mut self, cell: u32, switched: bool) -> storage::room::Shown {
        use storage::room::Shown;
        if switched {
            if let Some(shown) = self.held_switched(cell) {
                return shown;
            }
            let me = self.me;
            return Shown::Summed(self.room.summed(cell, &|author| author == me));
        }
        let (placed, left) = match self.room.since(cell) {
            Some(fresh) => {
                let (placed, left): (Vec<_>, Vec<_>) = fresh.into_iter().partition(|(_, at)| *at);
                (
                    placed.into_iter().map(|(key, _)| key).collect::<Vec<Op>>(),
                    left.into_iter().map(|(key, _)| key).collect::<Vec<Op>>(),
                )
            }
            None => (self.room.writes(cell).collect(), Vec::new()),
        };
        let (held, logs) = self
            .logged
            .get(&cell)
            .map_or((false, false), |logged| (logged.held > 0, logged.rows > 0));
        let carried: Vec<(Op, Carries)> =
            placed.iter().map(|key| (*key, self.carries(key))).collect();
        if held || carried.iter().any(|(_, carries)| carries.held) {
            return self.held_shown(cell, &carried, &left);
        }
        let logs = logs || carried.iter().any(|(_, carries)| carries.row);
        let me = self.me.account;
        let row = |key: &Op| match self.payload(key.0, key.1, key.2) {
            Some(Value::Bytes(row)) => Some(row.clone()),
            _ => None,
        };
        let shown = if logs {
            Shown::Logged {
                rows: placed
                    .iter()
                    .filter(|(author, ..)| author.account != me)
                    .filter_map(row)
                    .collect(),
                taken: left
                    .iter()
                    .filter(|(author, turn, _)| {
                        author.account != me && !self.room.live(*author, *turn)
                    })
                    .filter_map(row)
                    .collect(),
            }
        } else {
            Shown::Summed(self.room.summed(cell, &|_| true))
        };
        self.relog(cell, carried, &left);
        shown
    }

    /// docs/spec/sync/peers.yaml, Ranked, Released: a held field's cell, given the writes placed
    /// there since its last render and those taken out ([`Self::field_shown`]).
    fn held_shown(
        &mut self,
        cell: u32,
        placed: &[(Op, Carries)],
        left: &[Op],
    ) -> storage::room::Shown {
        let me = self.me;
        let placed_records = placed
            .iter()
            .filter(|((author, ..), _)| *author != me)
            .filter_map(|(key, _)| {
                let (writer, counter, rows, index) = self.record(key)?;
                Some(storage::room::Placed {
                    writer,
                    counter,
                    rank: self.rank(key.0, key.1, 0)?,
                    rows: rows.clone(),
                    index,
                })
            })
            .collect();
        let (mut taken, mut dropped) = (Vec::new(), Vec::new());
        for key in left.iter().filter(|(author, ..)| *author != me) {
            if let Some((writer, counter, ..)) = self.record(key) {
                if self.room.live(key.0, key.1) {
                    taken.push((writer, counter));
                } else {
                    dropped.push((writer, counter));
                }
            }
        }
        self.relog(cell, placed.to_vec(), left);
        storage::room::Shown::Held {
            principal: sequence::chunk::rank::Rank::roomed(&self.name),
            placed: placed_records,
            taken,
            dropped,
        }
    }

    /// A held field's cell rendered for a row an answer `switched`: every record its last render
    /// offered leaves, and its next render offers what then stands; none for any other cell.
    fn held_switched(&mut self, cell: u32) -> Option<storage::room::Shown> {
        let me = self.me;
        let logged = self.logged.get(&cell).filter(|logged| logged.held > 0)?;
        let (mut taken, mut dropped) = (Vec::new(), Vec::new());
        for key in logged.writes.keys().filter(|(author, ..)| *author != me) {
            if let Some((writer, counter, ..)) = self.record(key) {
                if self.room.live(key.0, key.1) {
                    taken.push((writer, counter));
                } else {
                    dropped.push((writer, counter));
                }
            }
        }
        self.unlog(cell);
        Some(storage::room::Shown::Held {
            principal: sequence::chunk::rank::Rank::roomed(&self.name),
            placed: Vec::new(),
            taken,
            dropped,
        })
    }

    /// The held record a write carries: its writer, counter, rows and writer's dictionary index.
    fn record(&self, key: &Op) -> Option<(sequence::Writer, i64, &Vec<u8>, Option<u32>)> {
        let Some(Value::Array(record)) = self.payload(key.0, key.1, key.2) else {
            return None;
        };
        let (writer, counter, rows, index) = match record.as_slice() {
            [
                Value::Bytes(writer),
                Value::Int64(counter),
                Value::Bytes(rows),
            ] => (writer, counter, rows, None),
            [
                Value::Bytes(writer),
                Value::Int64(counter),
                Value::Bytes(rows),
                Value::Int64(index),
            ] => (writer, counter, rows, Some(u32::try_from(*index).ok()?)),
            _ => return None,
        };
        Some((
            sequence::Writer(<[u8; sequence::WRITER]>::try_from(writer.as_slice()).ok()?),
            *counter,
            rows,
            index,
        ))
    }

    /// Whether a write carries another device's held record and another account's field-log row.
    fn carries(&self, key: &Op) -> Carries {
        Carries {
            held: key.0 != self.me && self.record(key).is_some(),
            row: key.0.account != self.me.account
                && matches!(self.payload(key.0, key.1, key.2), Some(Value::Bytes(_))),
        }
    }

    /// `cell`'s render took in `placed` and let `left` go: each record its renders no longer
    /// offer anywhere, once pruned, lets its values go.
    fn relog(&mut self, cell: u32, placed: Vec<(Op, Carries)>, left: &[Op]) {
        let walked = placed.len() + left.len();
        self.counts.rendered += u64::try_from(walked).unwrap_or(u64::MAX);
        let logged = self.logged.entry(cell).or_default();
        for (key, carries) in placed {
            if logged.writes.insert(key, carries).is_none() {
                logged.held += usize::from(carries.held);
                logged.rows += usize::from(carries.row);
                *self.offered.entry((key.0, key.1)).or_default() += 1;
            }
        }
        let mut gone = Vec::new();
        for key in left {
            if let Some(carries) = logged.writes.remove(key) {
                logged.held -= usize::from(carries.held);
                logged.rows -= usize::from(carries.row);
                gone.push((key.0, key.1));
            }
        }
        for record in gone {
            self.unoffer(record);
        }
    }

    /// `cell`'s writes leave its log, and its next render offers what then stands.
    fn unlog(&mut self, cell: u32) {
        self.room.untrack(cell);
        let Some(logged) = self.logged.remove(&cell) else {
            return;
        };
        self.counts.rendered += u64::try_from(logged.writes.len()).unwrap_or(u64::MAX);
        for (author, turn, _) in logged.writes.keys() {
            self.unoffer((*author, *turn));
        }
    }

    /// One write of `record` is offered no more: a pruned frame no cell offers lets its values go.
    fn unoffer(&mut self, record: (Author, u32)) {
        let left = self
            .offered
            .get(&record)
            .map_or_default(|count| count.saturating_sub(1));
        if left > 0 {
            self.offered.insert(record, left);
            return;
        }
        self.offered.remove(&record);
        if self.spent.remove(&record) {
            self.values.remove(&record);
        }
    }

    /// What `author`'s frame at `turn` writes at its op `op`, where this end holds it.
    fn payload(&self, author: Author, turn: u32, op: u32) -> Option<&Value> {
        self.values
            .get(&(author, turn))
            .and_then(|values| values.get(usize::try_from(op).ok()?))
            .and_then(Option::as_ref)
    }

    /// The cells of the row `(table, row)` this end numbered in `epoch`, its own cell among them,
    /// each by its field and whether it is a collaborative field's own.
    fn named_cells(
        &self,
        table: &str,
        row: &str,
        epoch: Option<Epoch>,
    ) -> impl Iterator<Item = (String, u32, bool)> + '_ {
        let (table, row) = (table.to_owned(), row.to_owned());
        self.cells
            .numbers
            .range((table.clone(), row.clone(), String::new(), None)..)
            .take_while(move |((at, id, _, _), _)| *at == table && *id == row)
            .filter(move |((_, _, _, at), _)| *at == epoch)
            .filter_map(|((_, _, field, _), (_, cell))| {
                let own = self.cells.names.get(usize::try_from(*cell).ok()?)?.3;
                Some((field.clone(), *cell, own))
            })
    }

    /// docs/spec/sync/peers.yaml, Released: the render [`Self::shown`] gave the row `(table, row)`
    /// reached no store, which files no such row: its next render offers its cells' writes again.
    pub fn unshown(&mut self, table: &str, row: &str) {
        let cells: Vec<u32> = self
            .cells
            .numbers
            .range((table.to_owned(), row.to_owned(), String::new(), None)..)
            .take_while(|((at, id, _, _), _)| at == table && id == row)
            .map(|(_, (_, cell))| *cell)
            .collect();
        for cell in cells {
            if self.logged.contains_key(&cell) {
                self.unlog(cell);
            }
        }
    }

    /// The room's id: its audience row's.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// docs/spec/sync/peers.yaml, Carried: the signed header's bytes and signature of the frame
    /// projecting another device's record `principal` of this end's account, which a carried push
    /// sends as its frame (`y`); none where this end holds none.
    #[must_use]
    pub fn carried(&self, principal: Principal) -> Option<(Vec<u8>, [u8; 64])> {
        self.room
            .principal(&principal.writer, principal.counter)
            .map(|(header, signature)| (header_bytes(header), *signature))
    }

    /// What the cell `(table, row, field)` renders over its landed content, none where this end
    /// never numbered it.
    #[must_use]
    pub fn render(&self, table: &str, row: &str, field: &str) -> Option<storage::room::Rendered> {
        let Presence::Here(epoch) = self.presence(table, row) else {
            return None;
        };
        let cell = self.cells.number(table, row, field, epoch)?;
        Some(self.room.render(cell))
    }

    fn rank(&self, author: Author, turn: u32, op: u32) -> Option<sequence::room::Rank> {
        self.room
            .header(author, turn)
            .map(|(header, _)| header.rank(op))
    }

    /// docs/spec/sync/peers.yaml, Departed: where the row `(table, row)` stands in this room, and
    /// the epoch this end's writes of it state. Its arrivals that stand, none withdrawn by its own
    /// author, are its epochs; one a standing departure left is closed. Two open and undecided at
    /// the row's unit hold it out; else the undecided one, or the greatest decided one, is its
    /// epoch; a row every arrival of which departed, or that never arrived and departed, is
    /// withheld.
    fn stands(&self, table: &str, row: &str) -> (Presence, Option<Epoch>) {
        let Some(moves) = self.moved.rows.get(&(table.to_owned(), row.to_owned())) else {
            return (Presence::Here(None), None);
        };
        let departed = |epoch: Option<Epoch>| {
            moves
                .departures
                .iter()
                .any(|((author, turn), (left, _))| *left == epoch && self.room.live(*author, *turn))
        };
        let mut arrived = false;
        let mut open: Vec<(bool, Option<sequence::room::Rank>, Epoch)> = Vec::new();
        for ((author, turn), (epoch, _, unit)) in &moves.arrivals {
            let withdrawn = moves
                .withdrawn
                .get(&epoch.digest)
                .is_some_and(|by| by.contains(author));
            if withdrawn || !self.room.live(*author, *turn) {
                continue;
            }
            arrived = true;
            if departed(Some(*epoch)) {
                continue;
            }
            open.push((
                self.room.decided(*unit, *author, *turn),
                self.rank(*author, *turn, 0),
                *epoch,
            ));
        }
        let undecided: Vec<&(bool, Option<sequence::room::Rank>, Epoch)> =
            open.iter().filter(|(decided, ..)| !decided).collect();
        match undecided[..] {
            [(_, _, epoch)] => (Presence::Here(Some(*epoch)), Some(*epoch)),
            [_, _, ..] => {
                let newest = undecided.iter().max_by_key(|(_, rank, _)| *rank);
                (Presence::HeldOut, newest.map(|(_, _, epoch)| *epoch))
            }
            [] => match open.iter().max_by_key(|(_, rank, _)| *rank) {
                Some((_, _, epoch)) => (Presence::Here(Some(*epoch)), Some(*epoch)),
                None if arrived || departed(None) => (Presence::Departed, None),
                None => (Presence::Here(None), None),
            },
        }
    }

    /// docs/spec/sync/peers.yaml, Departed: where the row `(table, row)` stands in this room.
    #[must_use]
    pub fn presence(&self, table: &str, row: &str) -> Presence {
        self.stands(table, row).0
    }

    /// Whether this end met the row `(table, row)` in this room: a frame or a landing numbered a
    /// cell of it, or a move named it.
    #[must_use]
    pub fn holds(&self, table: &str, row: &str) -> bool {
        self.moved
            .rows
            .contains_key(&(table.to_owned(), row.to_owned()))
            || self
                .cells
                .units
                .range((table.to_owned(), row.to_owned(), None, None)..)
                .next()
                .is_some_and(|((held, at, _, _), _)| held == table && at == row)
    }

    /// docs/spec/sync/peers.yaml, Departed: the departure of the row `(table, row)` from this room,
    /// its id alone, stating the epoch it leaves; none where the row is not here.
    #[must_use]
    pub fn departure(&self, table: &str, row: &str) -> Option<Named> {
        let Presence::Here(epoch) = self.presence(table, row) else {
            return None;
        };
        Some(Named {
            table: table.to_owned(),
            row: row.to_owned(),
            field: String::new(),
            own: false,
            effect: Effect::Reset,
            epoch,
            motion: Motion::Depart,
            value: None,
        })
    }

    /// docs/spec/sync/peers.yaml, Projected, Departed: the departures of the rows `push` moved out
    /// of this room: each row this end met here and holds here whose image `ours` no longer
    /// answers is this room's, its id alone.
    #[must_use]
    pub fn departures(
        &self,
        push: &Push,
        ours: &dyn Fn(&str, &str, Option<&Value>) -> bool,
    ) -> Vec<Named> {
        push.after_images
            .iter()
            .filter_map(|image| match image {
                Image::Value {
                    table,
                    row_id,
                    value,
                    ..
                } if !ours(table, row_id, Some(value)) && self.holds(table, row_id) => {
                    self.departure(table, row_id)
                }
                Image::Value { .. } | Image::Deleted { .. } => None,
            })
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Departed: `named`, a record's projection into this room, made
    /// the arrival of each row it writes that the record's departures, by row and digest, moved
    /// out of another room and that this end does not hold here.
    pub fn arrivals(
        &self,
        departed: &BTreeMap<(String, String), [u8; 32]>,
        named: &mut Vec<Named>,
    ) {
        let arrived: Vec<(String, String, [u8; 32])> = departed
            .iter()
            .filter(|((table, row), _)| {
                (!self.holds(table, row) || self.presence(table, row) == Presence::Departed)
                    && named
                        .iter()
                        .any(|write| write.table == *table && write.row == *row)
            })
            .map(|((table, row), digest)| (table.clone(), row.clone(), *digest))
            .collect();
        for (table, row, departure) in arrived {
            Self::arrival(&table, &row, departure, named);
        }
    }

    /// docs/spec/sync/peers.yaml, Departed: `named`, the row's whole state as its mover holds it,
    /// made the arrival of `(table, row)` from the departure `departure`: led by the row's own
    /// cell naming that departure, its writes of the row in the epoch the arrival opens.
    pub fn arrival(table: &str, row: &str, departure: [u8; 32], named: &mut Vec<Named>) {
        for write in named
            .iter_mut()
            .filter(|write| write.table == table && write.row == row)
        {
            write.epoch = None;
        }
        named.insert(
            0,
            Named {
                table: table.to_owned(),
                row: row.to_owned(),
                field: String::new(),
                own: false,
                effect: Effect::Reset,
                epoch: None,
                motion: Motion::Arrive(departure),
                value: None,
            },
        );
    }

    /// `named` with each staying write stating the epoch this end holds its row in, an arrival's
    /// writes of its row and every motion as given.
    fn stated(&self, named: &[Named]) -> Vec<Named> {
        let arrived: BTreeSet<(&str, &str)> = named
            .iter()
            .filter(|write| matches!(write.motion, Motion::Arrive(_)))
            .map(|write| (write.table.as_str(), write.row.as_str()))
            .collect();
        named
            .iter()
            .map(|write| {
                let mut stated = write.clone();
                if write.motion == Motion::Stay
                    && !arrived.contains(&(write.table.as_str(), write.row.as_str()))
                {
                    stated.epoch = self.stands(&write.table, &write.row).1;
                }
                stated
            })
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Departed: this end's own departures a standing departure of the
    /// same epoch outranks, each once, whose arrivals elsewhere it withdraws; only rows whose
    /// departures moved since the last read are judged.
    pub fn lost(&mut self) -> Vec<[u8; 32]> {
        let mut lost = Vec::new();
        for row in std::mem::take(&mut self.moved.contested) {
            let Some(moves) = self.moved.rows.get(&row) else {
                continue;
            };
            for ((author, turn), (left, op)) in &moves.departures {
                if *author != self.me || !self.room.live(*author, *turn) {
                    continue;
                }
                let Some(rank) = self.rank(*author, *turn, *op) else {
                    continue;
                };
                let beaten = moves.departures.iter().any(|((other, at), (epoch, by))| {
                    epoch == left
                        && self.room.live(*other, *at)
                        && self.rank(*other, *at, *by).is_some_and(|held| held > rank)
                });
                let Some((header, _)) = self.room.header(*author, *turn) else {
                    continue;
                };
                if beaten && self.moved.lost.insert(header.digest) {
                    lost.push(header.digest);
                }
            }
        }
        lost
    }

    /// docs/spec/sync/peers.yaml, Departed: this end's verdict withdrawing its own arrival that
    /// names the lost departure `departure`, framed and sent; none where it holds no such arrival
    /// or writes no frame.
    pub fn withdraw(
        &mut self,
        departure: &[u8; 32],
        sign: &mut dyn FnMut(&Digest) -> [u8; 64],
        lease: &dyn Lease,
    ) -> Option<Frame> {
        let (table, row, epoch) = self.moved.own.get(departure).cloned()?;
        let withdrawal = Named {
            table,
            row,
            field: String::new(),
            own: false,
            effect: Effect::Reset,
            epoch: Some(epoch),
            motion: Motion::Withdraw(epoch.digest),
            value: None,
        };
        self.frame(&[withdrawal], Principal::default(), sign, lease)
    }

    /// docs/spec/sync/peers.yaml, Ranked: one fold unit of the row `(table, row)` an answer
    /// carried, landed whole and kept with the room's frames, unless it repeats the unit's last
    /// landing, which then moves nothing: `unit` names its plain fields (empty) or one
    /// collaborative field, `cells` each cell's name and source, `marks` the unit's marks. A cell
    /// this end never numbered
    /// is numbered here, so a write reaching it later ranks against its floor; a source's op index is
    /// its write's place in the frame this end holds, the first where it holds none, whose turn the
    /// marks decide. A source whose frame inserted the row under the id its author minted names the
    /// row's hosted id landing (Released): the marks decide that frame's writes at every unit of
    /// the minted row too, so the row its insert brought goes as the hosted one lands, never
    /// showing twice.
    pub fn land(
        &mut self,
        table: &str,
        row: &str,
        unit: &str,
        cells: &[(String, Option<Reference>)],
        marks: Marks,
    ) {
        let own = !unit.is_empty();
        let epoch = self.stands(table, row).1;
        let number = self.cells.unit(table, row, own.then_some(unit), epoch);
        let mut numbered = Vec::with_capacity(cells.len());
        let cells: Vec<(String, Option<(Reference, u32)>)> = cells
            .iter()
            .map(|(name, source)| {
                let (_, cell) = self.cells.cell(table, row, name, own, epoch);
                let source = source.map(|reference| (reference, self.room.op(&reference, cell)));
                numbered.push((cell, source));
                (name.clone(), source)
            })
            .collect();
        let minted: BTreeSet<String> = if own {
            BTreeSet::new()
        } else {
            cells
                .iter()
                .filter_map(|(_, source)| source.as_ref())
                .flat_map(|(reference, _)| self.inserted(reference, table))
                .filter(|minted| minted != row)
                .collect()
        };
        if minted.is_empty() && self.room.repeats(number, &numbered, &marks) {
            return;
        }
        let landing = Landing {
            table: table.to_owned(),
            row: row.to_owned(),
            unit: unit.to_owned(),
            marks,
            cells,
            minted: minted.into_iter().collect(),
        };
        self.kept.landing(
            (table.to_owned(), row.to_owned(), unit.to_owned()),
            landing.encode(),
        );
        self.landed(&landing);
    }

    /// `landing` landed in the room order: its marks decide the frames they name at every unit
    /// of its row and of the rows it minted, and its sources set its cells' floors.
    fn landed(&mut self, landing: &Landing) {
        let Landing {
            table,
            row,
            unit,
            marks,
            cells,
            minted,
        } = landing;
        let own = !unit.is_empty();
        let epoch = self.stands(table, row).1;
        let number = self
            .cells
            .unit(table, row, own.then_some(unit.as_str()), epoch);
        let landed: Vec<(u32, Option<(Reference, u32)>)> = cells
            .iter()
            .map(|(name, source)| (self.cells.cell(table, row, name, own, epoch).1, *source))
            .collect();
        for minted in minted {
            let units: Vec<u32> = self
                .cells
                .units
                .range((table.clone(), minted.clone(), None, None)..)
                .take_while(|((at, id, _, _), _)| at == table && id == minted)
                .map(|(_, unit)| *unit)
                .collect();
            for unit in units {
                self.room.land(unit, &[], marks.clone());
            }
        }
        self.room.land(number, &landed, marks.clone());
    }

    /// The rows of `table` the frame `reference` names inserted, by the id its author minted, where
    /// this end holds that frame.
    fn inserted(&self, reference: &Reference, table: &str) -> Vec<String> {
        let Some((author, turn, cells)) = self.room.cells(reference) else {
            return Vec::new();
        };
        cells
            .iter()
            .enumerate()
            .filter_map(|(op, cell)| {
                let (at, id, field, ..) = self.cells.names.get(usize::try_from(*cell).ok()?)?;
                let stays = self
                    .moved
                    .motions
                    .get(&(author, turn, *cell))
                    .is_none_or(|motion| *motion == Motion::Stay);
                let image = self.payload(author, turn, u32::try_from(op).ok()?);
                (at == table
                    && field.is_empty()
                    && stays
                    && matches!(image, Some(Value::Object(_))))
                .then(|| id.clone())
            })
            .collect()
    }

    /// `named` numbered as this end numbers cells, a cell met first numbered now: a harness
    /// that writes and takes by number names its cells in its own order first.
    pub fn number(&mut self, named: &[Named]) -> Vec<Write> {
        self.cells.numbered(named)
    }

    /// A record's writes to rows `ours` answers are this room's, by name
    /// (docs/spec/sync/peers.yaml, Projected): what its run wrote, `written`, never the rest of the
    /// row its after-image holds (Effects), so a value another account's write rendered into the
    /// store's row never goes as this end's own.
    #[must_use]
    pub fn project(
        &self,
        (push, written, held): Record<'_>,
        ours: &dyn Fn(&str, &str, Option<&Value>) -> bool,
    ) -> Vec<Named> {
        self.stated(&self.cells.project((push, written, held), ours))
    }

    /// docs/spec/sync/peers.yaml, Ranked, Room: this end's own write of `named`, its body's digest
    /// and its header's under the room's id, the header signed by `sign` (the device key's
    /// signature of a digest), then sent as [`Self::write`] sends; none once a proof this end holds
    /// convicts it (Forked).
    pub fn frame(
        &mut self,
        named: &[Named],
        principal: Principal,
        sign: &mut dyn FnMut(&Digest) -> [u8; 64],
        lease: &dyn Lease,
    ) -> Option<Frame> {
        if self.silenced() {
            return None;
        }
        let named = self.stated(named);
        let body = body(&self.name, &named);
        let name = self.name.clone();
        let deletes: Vec<[u8; 32]> = self.deletes.keys().copied().collect();
        let (moved, cells, values, me) =
            (&mut self.moved, &mut self.cells, &mut self.values, self.me);
        let frame = self.room.compose(
            &mut |header| {
                values.insert(
                    (header.author, header.turn),
                    named.iter().map(|write| write.value.clone()).collect(),
                );
                moved.admit(cells, me, header, &named)
            },
            body,
            (principal.writer, principal.counter),
            deletes,
            &mut |header| {
                let digest = digest(&name, &header_bytes(header));
                (digest, sign(&digest))
            },
        );
        self.owe(principal);
        self.sent(&frame, lease);
        Some(frame)
    }

    /// docs/spec/sync/peers.yaml, Projected: this device's leases, each as its answer carried it,
    /// presented to every link now and to each as it opens.
    pub fn present(&mut self, leases: Vec<Vec<u8>>) {
        if leases == self.leases {
            return;
        }
        self.leases = leases;
        let links: Vec<u32> = self.links.keys().copied().collect();
        for link in links {
            for lease in &self.leases {
                self.out.push(Out::Send {
                    link,
                    message: Box::new(Message::Lease {
                        lease: lease.clone(),
                    }),
                });
            }
        }
    }

    /// Whether `signature` is the device key's the room's logs give `header`'s author, of the
    /// header's digest.
    fn signed(&self, header: &Header, signature: &[u8; 64]) -> bool {
        self.keys
            .get(&header.author)
            .is_some_and(|key| seal::roomed_by(key, &header.digest, signature))
    }

    /// `message` as the wire carries it: its length, then its body, a frame's writes named.
    #[must_use]
    pub fn encode(&mut self, message: &Message) -> Vec<u8> {
        let bytes = match message {
            Message::Frame {
                header,
                signature,
                writes,
            } => Wired::Frame {
                header: header.clone(),
                signature: *signature,
                writes: writes.as_deref().map(|writes| self.spoken(header, writes)),
            }
            .encode(),
            other => Wired::Message(other.clone()).encode(),
        };
        if matches!(message, Message::Keys { .. }) {
            self.counts.key_bytes += bytes.len() as u64;
        }
        self.counts.bytes_out += bytes.len() as u64;
        bytes
    }

    /// docs/spec/sync/peers.yaml, Signed, Bounded: bytes of `link`'s stream, read as whole
    /// messages behind what it held; each frame checked at the wire, its header's digest the
    /// room's, its signature its author's device key's, its body's digest the header's, before
    /// [`Self::received`] takes it. A message past the bound, bytes that do not decode or a frame
    /// that does not verify faults the link.
    pub fn bytes(&mut self, link: u32, bytes: &[u8], lease: &dyn Lease) {
        self.counts.bytes_in += bytes.len() as u64;
        let Some(far) = self.links.get_mut(&link) else {
            return;
        };
        far.inbound.extend(bytes);
        let mut messages = Vec::new();
        let mut fault = false;
        loop {
            match far.inbound.next(BOUND) {
                Next::Whole(body) => {
                    let Ok(wired) = Wired::decode(body, &self.name) else {
                        fault = true;
                        break;
                    };
                    messages.push(wired);
                }
                Next::Partial => break,
                Next::Past | Next::Garbled => {
                    fault = true;
                    break;
                }
            }
        }
        far.inbound.settle(&mut self.counts.copied);
        for wired in messages {
            let message = match wired {
                Wired::Message(message) => message,
                Wired::Frame {
                    header,
                    signature,
                    writes,
                } => {
                    let bodied = writes
                        .as_ref()
                        .is_none_or(|writes| body(&self.name, writes) == header.body);
                    if !bodied || !self.signed(&header, &signature) {
                        self.counts.forged += 1;
                        fault = true;
                        break;
                    }
                    let writes = writes.map(|writes| self.admit(&header, &writes));
                    Message::Frame {
                        writes,
                        header,
                        signature,
                    }
                }
            };
            self.received(link, message, lease);
        }
        if fault {
            self.out.push(Out::Fault { link });
            self.unlinked(link);
        }
    }

    /// docs/spec/storage/durability.md, Marker: a frame this end now holds, kept in its wire form
    /// for the store.
    fn keep(&mut self, frame: &Frame) {
        let wired = Wired::Frame {
            header: frame.header.clone(),
            signature: frame.signature,
            writes: Some(self.spoken(&frame.header, &frame.writes)),
        };
        self.kept
            .frame((frame.header.author, frame.header.turn), wired.encode());
    }

    /// docs/spec/sync/peers.yaml, Forked: the frames decided since the last prune let go, each
    /// rewritten in the store as its signed header or dropped with its verdict; a frame that moves
    /// a row stays whole (Departed), and one of this device's own records stays until its answer.
    fn prune(&mut self) {
        let (motions, owed, me) = (&self.moved.motions, &self.owed, self.me);
        let pruned = self.room.prune(&mut |header| {
            let (author, turn) = (header.author, header.turn);
            if motions
                .range((author, turn, 0)..=(author, turn, u32::MAX))
                .next()
                .is_some()
            {
                Hold::Keep
            } else if author.account == me.account
                && owed.contains(&(header.writer, header.counter))
            {
                Hold::Owe
            } else {
                Hold::Free
            }
        });
        for (author, turn, left) in pruned {
            if self.offered.contains_key(&(author, turn)) {
                self.spent.insert((author, turn));
            } else {
                self.values.remove(&(author, turn));
            }
            match left {
                Pruned::Header => {
                    if let Some((header, signature)) = self.room.header(author, turn) {
                        let entry = Wired::Frame {
                            header: header.clone(),
                            signature: *signature,
                            writes: None,
                        }
                        .encode();
                        self.kept.headed((author, turn), entry);
                    }
                }
                Pruned::Gone => {
                    self.kept.gone((author, turn));
                    self.retire((author, turn));
                }
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Superseded: the claims of records decided wherever this end
    /// showed them go, for no later own record claims them, so the claims held number at most
    /// the cells the undecided foreign records write.
    fn unclaim(&mut self) {
        for (author, turn) in self.room.left() {
            let claimed: Vec<(Author, u32, Place)> = self
                .claimants
                .range((author, turn, Place::default())..)
                .map(|(key, _)| key)
                .take_while(|(held, at, _)| *held == author && *at == turn)
                .cloned()
                .collect();
            for key in claimed {
                self.claimants.remove(&key);
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Superseded: a claim the queued push `push` carries, its claimed
    /// record's signed header `header` over `cells`, as a reopen finds it: each cell claimed by
    /// that push again, so a later own record over it claims it no second time.
    pub fn reclaim(&mut self, push: &str, header: &[u8], cells: &[Place]) {
        let Ok(header) = Header::decode(header, digest(&self.name, header)) else {
            return;
        };
        let held = self.claimed.entry(push.to_owned()).or_default();
        for cell in cells {
            self.claimants
                .insert((header.author, header.turn, cell.clone()), push.to_owned());
            held.push((header.author, header.turn, cell.clone()));
        }
    }

    /// docs/spec/sync/peers.yaml, Superseded: the foreign cells own records claim, each once.
    #[must_use]
    pub fn claimants(&self) -> usize {
        self.claimants.len()
    }

    /// docs/spec/storage/durability.md, Marker: the frames this end took or wrote since the last
    /// keep, kept in `store` under the room's id in the order this end took them, so a reopen
    /// takes them again in that order before any is sent.
    pub fn persist(&mut self, store: &EmbeddedStore) -> Result<(), StorageError> {
        self.prune();
        self.unclaim();
        if self.kept.written.is_empty() && self.kept.dropped.is_empty() {
            return Ok(());
        }
        let written = std::mem::take(&mut self.kept.written);
        let dropped = std::mem::take(&mut self.kept.dropped);
        store.rooms().keep(&self.name, &written, &dropped)
    }

    /// What `store` kept of this room, taken again in the order this end first took it: its
    /// frames, each `rejected` after its frame, decided again, each membership delete held,
    /// withholding its account again, and each unit's last landing, landed again: the room order,
    /// its conviction index, its decided frames, its verdicts, its deletes and this end's own turns
    /// stand as they stood. Answers how many entries it took.
    pub fn restore(&mut self, store: &EmbeddedStore) -> Result<u64, StorageError> {
        let kept = store.rooms().read(&self.name)?;
        for (at, bytes) in &kept {
            self.kept.read(*at);
            let mut reader = Reader::new(bytes);
            let body = reader
                .count()
                .ok()
                .and_then(|length| bytes.get(reader.at()..reader.at() + length))
                .ok_or_else(undecoded)?;
            let mut tagged = Reader::new(body);
            if matches!(tagged.u64(), Ok(LANDED)) {
                let landing = Landing::decode(&mut tagged).map_err(|_| undecoded())?;
                let unit = (
                    landing.table.clone(),
                    landing.row.clone(),
                    landing.unit.clone(),
                );
                if let Some(before) = self.kept.landings.insert(unit, *at) {
                    self.kept.dropped.push(before);
                }
                self.landed(&landing);
                continue;
            }
            let (header, signature, writes) = match Wired::decode(body, &self.name) {
                Ok(Wired::Frame {
                    header,
                    signature,
                    writes,
                }) => (header, signature, writes),
                Ok(Wired::Message(Message::Rejected {
                    author,
                    turn,
                    signature,
                })) => {
                    self.rejections.insert((author, turn), signature);
                    self.verdicted(author, turn);
                    if let Some(before) = self.kept.verdicts.insert((author, turn), *at) {
                        self.kept.dropped.push(before);
                    }
                    continue;
                }
                Ok(Wired::Message(Message::Delete { deletion })) => {
                    match self.held(&deletion) {
                        Deleted::New(statement) => {
                            self.kept.deletes.insert(statement, *at);
                        }
                        Deleted::Held | Deleted::Refused => self.kept.dropped.push(*at),
                    }
                    continue;
                }
                Ok(Wired::Message(Message::Proof { proof })) => {
                    let author = proof.first.0.author;
                    if self.room.prove(*proof) {
                        if let Some(before) = self.kept.proofs.insert(author, *at) {
                            self.kept.dropped.push(before);
                        }
                    } else {
                        self.kept.dropped.push(*at);
                    }
                    continue;
                }
                _ => return Err(undecoded()),
            };
            self.kept
                .frames
                .entry((header.author, header.turn))
                .or_default()
                .push(*at);
            let key = (header.author, header.turn);
            match writes {
                Some(writes) => {
                    let writes = self.admit(&header, &writes);
                    self.room.take(&Frame {
                        header,
                        signature,
                        writes,
                    });
                }
                None => {
                    self.room.take_header(&header, signature);
                }
            }
            self.verdicted(key.0, key.1);
        }
        // The proofs taken again are kept already, and each goes to a link whose `hello` names
        // its author.
        self.room.proved();
        Ok(kept.len() as u64)
    }

    /// docs/spec/sync/peers.yaml, Superseded: the foreign records this end holds placed and
    /// undecided at the plain cells `named` writes, a record of another account's each, with the
    /// cells it overwrites, claimed by this device's record whose push is `push`; called at its
    /// commit, before its own frame places. Each foreign cell is claimed once, by the first own
    /// record that overwrote it: a later one claims only what was placed there since, so a commit
    /// costs the cells it writes and the foreign writes newly placed there. A collaborative field's
    /// or a count's cell is never claimed, for a record writing an order-free op is never refused.
    /// The deployment keeps only the claims whose cells the record's run read none of.
    pub fn claims(&mut self, named: &[Named], push: &str) -> Vec<Claim> {
        self.unclaim();
        let mut claimed: BTreeMap<(Author, u32), Vec<Place>> = BTreeMap::new();
        let arrived: BTreeSet<(&str, &str)> = named
            .iter()
            .filter(|write| matches!(write.motion, Motion::Arrive(_)))
            .map(|write| (write.table.as_str(), write.row.as_str()))
            .collect();
        for write in named {
            if write.own
                || write.field.is_empty()
                || arrived.contains(&(write.table.as_str(), write.row.as_str()))
            {
                continue;
            }
            let Some(cell) = self
                .cells
                .number(&write.table, &write.row, &write.field, write.epoch)
            else {
                continue;
            };
            let place = (write.table.clone(), write.row.clone(), write.field.clone());
            let records: BTreeSet<(Author, u32)> = match self.room.since(cell) {
                Some(fresh) => fresh
                    .into_iter()
                    .filter(|(_, placed)| *placed)
                    .map(|((author, turn, _), _)| (author, turn))
                    .collect(),
                None => self.room.placed(cell).into_iter().collect(),
            };
            for (author, turn) in records {
                if author.account != self.me.account
                    && !self.claimants.contains_key(&(author, turn, place.clone()))
                {
                    claimed
                        .entry((author, turn))
                        .or_default()
                        .push(place.clone());
                }
            }
        }
        let mut made = Vec::new();
        for ((author, turn), cells) in claimed {
            let Some((header, signature)) = self.room.header(author, turn) else {
                continue;
            };
            let claim = Claim {
                principal: Principal::of(header),
                header: header_bytes(header),
                signature: *signature,
                cells: cells.clone(),
            };
            let held = self.claimed.entry(push.to_owned()).or_default();
            for place in cells {
                self.claimants
                    .insert((author, turn, place.clone()), push.to_owned());
                held.push((author, turn, place));
            }
            made.push(claim);
        }
        made
    }

    /// docs/spec/sync/peers.yaml, Superseded: the own record whose push is `push` settled; were it
    /// refused, the foreign cells it claimed are free again, and the next own record over each
    /// claims what stands placed there.
    pub fn settled(&mut self, push: &str, rejected: bool) {
        let Some(claimed) = self.claimed.remove(push) else {
            return;
        };
        if !rejected {
            return;
        }
        for (author, turn, place) in claimed {
            let (table, row, field) = &place;
            let cells: Vec<u32> = self
                .cells
                .numbers
                .range((table.clone(), row.clone(), field.clone(), None)..)
                .take_while(|((at, id, name, _), _)| at == table && id == row && name == field)
                .map(|(_, (_, cell))| *cell)
                .collect();
            let key = (author, turn, place);
            if self.claimants.get(&key).is_some_and(|by| by == push) {
                self.claimants.remove(&key);
                for cell in cells {
                    self.room.untrack(cell);
                }
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Observed: each author's route.
    #[must_use]
    pub fn routes(&self) -> Vec<(Author, Route)> {
        self.members
            .values()
            .filter_map(|author| Some((*author, self.routes.route(packed(*author))?)))
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Observed: each delete held, its account and the member devices
    /// whose frames show they hold it.
    #[must_use]
    pub fn removals(&self) -> Vec<(u32, u32)> {
        self.deletes
            .iter()
            .map(|(digest, (account, _))| {
                let holders = self.carriers.get(digest).map_or_default(BTreeSet::len);
                (*account, u32::try_from(holders).unwrap_or(u32::MAX))
            })
            .collect()
    }
}

/// Whether a row, given its image, is the room's at a place of [`frames`]' streams.
pub type Ours<'a> = dyn Fn(usize, &str, &str, Option<&Value>) -> bool + 'a;

/// A record as its room frames project it: its push, what its run wrote, and each of its held
/// records' writer and rows as a room frame spells them, by `push.held`'s order
/// (docs/spec/sync/peers.yaml, Ranked).
pub type Record<'a> = (&'a Push, &'a Writes, &'a [storage::room::Framed]);

/// What frames a room's writes at a place of [`frames`]' streams, answering the frame's digest,
/// none where that stream writes no frame (docs/spec/sync/peers.yaml, Forked).
pub type Framer<'a> = dyn FnMut(usize, &mut Stream, &[Named]) -> Option<[u8; 32]> + 'a;

/// docs/spec/sync/peers.yaml, Released: one row's render, by its table and the id its frames name
/// it by, and what each of its plain cells shows, by field.
pub type Rendered = (String, String, Vec<(String, storage::room::Shown)>);

/// A cell by its name: its table, row and field, and the row's epoch it is a cell of.
type Name = (String, String, String, Option<Epoch>);

/// docs/spec/sync/peers.yaml, Projected, Departed: the commit of `push`, whose run wrote `written`,
/// projected into the room of each of `streams`, `ours` answering whether a row, given its whole
/// image, is the room's at that place,
/// framed by `frame` (given the room's place, its stream and its writes, it answers the frame's
/// digest). A room the record moves a row out of frames first, its departures and the rest of its
/// projection in its one frame, so the arrival of that row elsewhere names that frame's digest; a
/// room the record writes nothing of frames nothing.
pub fn frames(
    streams: &mut [&mut Stream],
    (push, written, held): Record<'_>,
    ours: &Ours<'_>,
    frame: &mut Framer<'_>,
) {
    let mut departed: BTreeMap<(String, String), [u8; 32]> = BTreeMap::new();
    let mut framed: BTreeSet<usize> = BTreeSet::new();
    for leaving in [true, false] {
        for (at, stream) in streams.iter_mut().enumerate() {
            if framed.contains(&at) {
                continue;
            }
            let ours = |table: &str, row: &str, value: Option<&Value>| ours(at, table, row, value);
            let mut named = stream.departures(push, &ours);
            if leaving == named.is_empty() {
                continue;
            }
            framed.insert(at);
            let left: Vec<(String, String)> = named
                .iter()
                .map(|departure| (departure.table.clone(), departure.row.clone()))
                .collect();
            named.extend(stream.project((push, written, held), &ours));
            if named.is_empty() {
                continue;
            }
            stream.arrivals(&departed, &mut named);
            let Some(digest) = frame(at, stream, &named) else {
                continue;
            };
            for row in left {
                departed.insert(row, digest);
            }
        }
    }
}

/// docs/spec/sync/peers.yaml, Projected: the cells of one room's rows, each a fold unit's: a row's
/// plain fields one unit, each collaborative field its own. Each end numbers them in the order it
/// meets them, so the wire names them and each end maps the names to its own numbers.
#[derive(Default)]
pub struct Cells {
    units: BTreeMap<(String, String, Option<String>, Option<Epoch>), u32>,
    numbers: BTreeMap<Name, (u32, u32)>,
    /// Each cell's name by its number, whether its unit is a collaborative field's own, and the
    /// row's epoch it is a cell of (docs/spec/sync/peers.yaml, Departed).
    names: Vec<(String, String, String, bool, Option<Epoch>)>,
}

impl Cells {
    fn unit(&mut self, table: &str, row: &str, field: Option<&str>, epoch: Option<Epoch>) -> u32 {
        let next = u32::try_from(self.units.len()).unwrap_or(u32::MAX);
        *self
            .units
            .entry((
                table.to_owned(),
                row.to_owned(),
                field.map(str::to_owned),
                epoch,
            ))
            .or_insert(next)
    }

    fn cell(
        &mut self,
        table: &str,
        row: &str,
        field: &str,
        own: bool,
        epoch: Option<Epoch>,
    ) -> (u32, u32) {
        let key = (table.to_owned(), row.to_owned(), field.to_owned(), epoch);
        if let Some(held) = self.numbers.get(&key) {
            return *held;
        }
        let unit = self.unit(table, row, own.then_some(field), epoch);
        let cell = u32::try_from(self.numbers.len()).unwrap_or(u32::MAX);
        self.numbers.insert(key, (unit, cell));
        self.names.push((
            table.to_owned(),
            row.to_owned(),
            field.to_owned(),
            own,
            epoch,
        ));
        (unit, cell)
    }

    /// The number of the cell `(table, row, field)` in `epoch`, where this end numbered it.
    fn number(&self, table: &str, row: &str, field: &str, epoch: Option<Epoch>) -> Option<u32> {
        self.numbers
            .get(&(table.to_owned(), row.to_owned(), field.to_owned(), epoch))
            .map(|(_, cell)| *cell)
    }

    /// One write by its cell's name, the epoch it is in stated; none for a cell this end never
    /// numbered.
    fn name(&self, write: &Write) -> Option<Named> {
        let (table, row, field, own, epoch) = self.names.get(usize::try_from(write.cell).ok()?)?;
        Some(Named {
            table: table.clone(),
            row: row.clone(),
            field: field.clone(),
            own: *own,
            effect: write.effect,
            epoch: *epoch,
            motion: Motion::Stay,
            value: None,
        })
    }

    /// `writes` by their cells' names; a write of a cell this end never numbered names nothing.
    #[must_use]
    pub fn named(&self, writes: &[Write]) -> Vec<Named> {
        writes.iter().filter_map(|write| self.name(write)).collect()
    }

    /// `named` by this end's numbers, each in the epoch it states, numbering a cell it meets first.
    pub fn numbered(&mut self, named: &[Named]) -> Vec<Write> {
        named
            .iter()
            .map(|write| {
                let (unit, cell) = self.cell(
                    &write.table,
                    &write.row,
                    &write.field,
                    write.own,
                    write.epoch,
                );
                Write {
                    unit,
                    cell,
                    effect: write.effect,
                }
            })
            .collect()
    }

    /// A record's room frame writes: what its run wrote, `written`, of rows `ours` answers are
    /// this room's, given the row's whole image in `push` where the record holds it, and nothing of
    /// another table or room (docs/spec/sync/peers.yaml, Effects). Each plain field it set resets
    /// its cell with its value and each it unset with none, an inserted row its row cell with its
    /// image, a deleted row its row cell, and a collaborative field's rows its field's cell, each
    /// carrying its field-log row; a held field's record carries its writer, its counter and its
    /// rows as `held` spells them, by `push.held`'s order (Ranked).
    #[must_use]
    pub fn project(
        &self,
        (push, written, held): Record<'_>,
        ours: &dyn Fn(&str, &str, Option<&Value>) -> bool,
    ) -> Vec<Named> {
        let whole: BTreeMap<(&str, &str), &Value> = push
            .after_images
            .iter()
            .filter_map(|image| match image {
                Image::Value {
                    table,
                    row_id,
                    value,
                    ..
                } => Some(((table.as_str(), row_id.as_str()), value)),
                Image::Deleted { .. } => None,
            })
            .collect();
        let mut writes = Vec::new();
        let mut rows: BTreeSet<(&str, &str)> = BTreeSet::new();
        let inserted: BTreeSet<(&str, &str)> = push
            .inserts
            .iter()
            .map(|insert| (insert.table.as_str(), insert.local_id.as_str()))
            .collect();
        let mut unsets = written.unset.iter().peekable();
        for (at, image) in written.images.iter().enumerate() {
            let unset = unsets
                .next_if(|unset| usize::try_from(unset.image) == Ok(at))
                .map_or(&[][..], |unset| unset.fields.as_slice());
            match image {
                Image::Value {
                    table,
                    row_id,
                    value: Value::Object(set),
                    ..
                } if ours(
                    table,
                    row_id,
                    whole.get(&(table.as_str(), row_id.as_str())).copied(),
                ) =>
                {
                    rows.insert((table, row_id));
                    if inserted.contains(&(table.as_str(), row_id.as_str())) {
                        let mut insert = Self::reset(table, row_id, "", false);
                        insert.value = Some(Value::Object(set.clone()));
                        writes.push(insert);
                    }
                    for (field, held) in set
                        .iter()
                        .map(|(field, held)| (field, Some(held)))
                        .chain(unset.iter().map(|field| (field.as_str(), None)))
                    {
                        if field.starts_with('_') {
                            continue;
                        }
                        let mut reset = Self::reset(table, row_id, field, false);
                        reset.value = held.cloned();
                        writes.push(reset);
                    }
                }
                Image::Deleted { table, row_id } if ours(table, row_id, None) => {
                    writes.push(Self::reset(table, row_id, "", false));
                }
                Image::Value { .. } | Image::Deleted { .. } => {}
            }
        }
        for (table, row, field, sum, value) in Self::fielded(push, held) {
            if rows.contains(&(table.as_str(), row.as_str())) || ours(table, row, None) {
                writes.push(Named {
                    table: table.clone(),
                    row: row.clone(),
                    field: field.clone(),
                    own: true,
                    effect: sum.map_or(Effect::Reset, Effect::Sum),
                    epoch: None,
                    motion: Motion::Stay,
                    value,
                });
            }
        }
        writes
    }

    /// A record's collaborative writes, each its table, row and field, the sum a count's carries
    /// and what it writes: a field-log row its row's bytes, a held record its writer, counter and
    /// rows as `held` spells them (docs/spec/sync/peers.yaml, Ranked), none where its field no
    /// longer holds it.
    fn fielded<'a>(
        push: &'a Push,
        held: &'a [storage::room::Framed],
    ) -> impl Iterator<
        Item = (
            &'a String,
            &'a String,
            &'a String,
            Option<i64>,
            Option<Value>,
        ),
    > + 'a {
        let logged = push.fields.iter().map(|field| {
            let sum = Self::sum(&field.row);
            let value = sum.is_none().then(|| Value::Bytes(field.row.clone()));
            (&field.table, &field.row_id, &field.field, sum, value)
        });
        let records =
            push.held
                .iter()
                .zip(held.iter().map(Some).chain(std::iter::repeat(None)))
                .map(|(record, spelled)| {
                    let value = spelled.filter(|(_, _, rows)| !rows.is_empty()).map(
                        |(writer, index, rows)| {
                            let mut parts = vec![
                                Value::Bytes(writer.0.to_vec()),
                                Value::Int64(record.counter),
                                Value::Bytes(rows.clone()),
                            ];
                            parts.extend(index.map(|index| Value::Int64(i64::from(index))));
                            Value::Array(parts)
                        },
                    );
                    (&record.table, &record.row_id, &record.name, None, value)
                });
        logged.chain(records)
    }

    /// docs/spec/sync/peers.yaml, Ranked: a count's write crosses as the sum of its differences,
    /// which adds over whatever reset stands; any other collaborative write resets its cell.
    fn sum(row: &[u8]) -> Option<i64> {
        let row = sequence::fold::Row::decode(row).ok()?;
        let mut sum: i64 = 0;
        for op in &row.ops {
            match op.form {
                sequence::fold::Form::Count { diff } if op.path.is_empty() => {
                    sum = sum.checked_add(diff)?;
                }
                _ => return None,
            }
        }
        (!row.ops.is_empty()).then_some(sum)
    }

    fn reset(table: &str, row: &str, field: &str, own: bool) -> Named {
        Named {
            table: table.to_owned(),
            row: row.to_owned(),
            field: field.to_owned(),
            own,
            effect: Effect::Reset,
            epoch: None,
            motion: Motion::Stay,
            value: None,
        }
    }
}
