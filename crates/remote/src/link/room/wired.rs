//! A message's bytes: the tags, `Wired`'s encoding and decoding, the stored landing, and the room rows an answer carried.

use super::types::{Deletion, Message, Named};
use super::{
    Author, Digest, Domain, Epoch, Hasher, Head, Header, Marks, Proof, Reader, Reference, Refusal,
    StorageError, Tip, Writer, wire,
};
use storage::room::UnitLanded;

/// The statement tag of a room verdict, apart from the session's `rejected` (1) and `noted` (2).
pub(super) const ROOM_REJECTED: u8 = 3;

/// docs/spec/sync/peers.yaml, Keyrings: tips a link told: the link, its tips of the room's
/// audience keyring, and whether they answer this end's.
pub type Told = (u32, Vec<Tip>, bool);

pub(super) const HELLO: u64 = 0;
pub(super) const DELETE: u64 = 1;
pub(super) const FRAME: u64 = 2;
pub(super) const HEADS: u64 = 3;
pub(super) const ACKED: u64 = 4;
pub(super) const TAKE: u64 = 5;
pub(super) const PROOF: u64 = 7;
pub(super) const TIPS: u64 = 8;
/// The tag a `Keys` message's body opens with.
pub const KEYS: u64 = 9;
pub(super) const UNDECIDED: u64 = 10;
pub(super) const REJECTED: u64 = 11;
pub(super) const CHAIN: u64 = 12;
pub(super) const HOLDS: u64 = 14;
pub(super) const LANE: u64 = 15;
pub(super) const CARRIED: u64 = 16;

/// A message as the wire carries it, its frames' writes named.
pub(super) enum Wired {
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
pub(super) fn undecoded() -> StorageError {
    StorageError::IncompatibleStore("a kept room frame does not decode".to_owned())
}

pub(super) fn author_encode(out: &mut Writer, author: Author) {
    out.u32(author.account);
    out.u32(author.device);
}

pub(super) fn author_decode(input: &mut Reader<'_>) -> Result<Author, Refusal> {
    Ok(Author {
        account: input.u32()?,
        device: input.u32()?,
    })
}

pub(super) fn header_bytes(header: &Header) -> Vec<u8> {
    let mut out = Writer::new();
    header.encode(&mut out);
    out.finish()
}

/// docs/spec/sync/peers.yaml, Room
pub use storage::room::digest;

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

fn carried_encode(out: &mut Writer, replica: &wire::Replica, push: &storage::push::Push) {
    out.u64(CARRIED);
    out.raw(&replica.id);
    out.raw(&replica.root);
    push.encode(out);
}

pub(super) fn signed_encode(out: &mut Writer, (header, signature): &(Header, [u8; 64])) {
    out.bytes(&header_bytes(header));
    out.raw(signature);
}

pub(super) fn signed_decode(
    input: &mut Reader<'_>,
    room: &str,
) -> Result<(Header, [u8; 64]), Refusal> {
    let bytes = input.slice()?;
    let header = Header::decode(bytes, digest(room, bytes))?;
    Ok((header, input.array::<64>()?))
}

impl Wired {
    pub(super) fn encode(&self) -> Vec<u8> {
        let mut body = Writer::new();
        self.body(&mut body);
        let body = body.finish();
        let mut out = Writer::with_capacity(body.len() + 10);
        out.count(body.len());
        out.raw(&body);
        out.finish()
    }

    pub(super) fn body(&self, out: &mut Writer) {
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
            Message::Hello { vector, log, first } => {
                out.u64(HELLO);
                out.count(vector.len());
                for (author, turn, chain) in vector {
                    author_encode(out, *author);
                    out.u32(*turn);
                    out.raw(chain);
                }
                out.u32(log.0);
                out.u32(log.1);
                out.u32(*first);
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
            Message::Holds { author, turn } => {
                out.u64(HOLDS);
                author_encode(out, *author);
                out.u32(*turn);
            }
            Message::Lane { up } => {
                out.u64(LANE);
                out.bool(*up);
            }
            Message::Carried { replica, push } => carried_encode(out, replica, push),
            Message::Chain { headers } => {
                out.u64(CHAIN);
                out.count(headers.len());
                for signed in headers {
                    signed_encode(out, signed);
                }
            }
        }
    }

    pub(super) fn decode(bytes: &[u8], room: &str) -> Result<Self, Refusal> {
        let mut input = Reader::new(bytes);
        let wired = match input.tag(CARRIED + 1)? {
            HELLO => Self::Message(Message::Hello {
                vector: input.list(&mut |input| {
                    Ok((author_decode(input)?, input.u32()?, input.array::<32>()?))
                })?,
                log: (input.u32()?, input.u32()?),
                first: input.u32()?,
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
            CHAIN => Self::Message(Message::Chain {
                headers: input.list(&mut |input| signed_decode(input, room))?,
            }),
            HOLDS => Self::Message(Message::Holds {
                author: author_decode(&mut input)?,
                turn: input.u32()?,
            }),
            LANE => Self::Message(Message::Lane { up: input.bool()? }),
            CARRIED => Self::Message(Message::Carried {
                replica: wire::Replica {
                    id: input.array::<16>()?,
                    root: input.array::<16>()?,
                },
                push: Box::new(storage::push::Push::decode(&mut input)?),
            }),
            _ => return Err(input.refusal_at(0, "a room message's tag")),
        };
        input.finish()?;
        Ok(wired)
    }
}

/// docs/spec/sync/peers.yaml, Ranked: one fold unit an answer carried, by name: its plain fields
/// (empty) or one collaborative field, its marks, each cell's name and source, and, for the plain
/// unit, the row's epoch at the deployment (Departed).
pub use storage::room::Unit;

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
            let epoch = input.option(&mut |input| {
                let arrival = Reference::read(input)?;
                Ok(Epoch {
                    author: arrival.author,
                    turn: arrival.turn,
                    digest: arrival.digest,
                })
            })?;
            units.push((unit, marks, cells, epoch));
        }
        rows.push((table, row, units));
    }
    input.finish()?;
    Ok(rows)
}

/// docs/spec/sync/peers.yaml, Ranked: [`units`] as the page commit lands them, read at `ts`.
///
/// # Errors
/// Bytes that are not that encoding.
pub fn landed(bytes: &[u8], ts: Option<i64>) -> Result<storage::room::LandedUnits, Refusal> {
    Ok(units(bytes)?
        .into_iter()
        .map(|(table, row, units)| {
            let plain = units
                .iter()
                .find(|(unit, ..)| unit.is_empty())
                .and_then(|(.., epoch)| *epoch);
            let units = units
                .into_iter()
                .map(|(unit, marks, cells, epoch)| {
                    let epoch = plain.or(epoch);
                    let cells = cells
                        .into_iter()
                        .map(|(name, source)| (name, source.map(|reference| (reference, 0))))
                        .collect();
                    let landing = UnitLanded {
                        ts,
                        marks,
                        cells,
                        minted: Vec::new(),
                        epoch,
                    };
                    (unit, landing)
                })
                .collect();
            (table, row, units)
        })
        .collect())
}
