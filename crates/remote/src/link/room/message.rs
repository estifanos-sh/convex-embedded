//! docs/spec/sync/link.yaml, Framed

use sequence::room::Header;
use storage::StorageError;
use storage::room::{signed_decode, signed_encode};
use value::{Digest, Domain, Hasher, Reader, Refusal, Writer};

use super::types::{Deletion, author_decode, author_encode};
use super::{Author, FrameId, Named, Proof, Verdict};
use crate::link::fingers::Head;
use crate::link::wire::{self, Records, Tip};

const HELLO: u64 = 0;
const DELETE: u64 = 1;
/// docs/spec/sync/peers.yaml, Forked
pub const FRAME: u64 = 2;
const HEADS: u64 = 3;
const ACKED: u64 = 4;
const TAKE: u64 = 5;
const PROOF: u64 = 7;
/// docs/spec/sync/peers.yaml, Keyrings
pub const TIPS: u64 = 8;
/// docs/spec/sync/peers.yaml, Keyrings
pub const KEYS: u64 = 9;
const UNDECIDED: u64 = 10;
const REJECTED: u64 = 11;
const CHAIN: u64 = 12;
const HOLDS: u64 = 14;
const LANE: u64 = 15;
const CARRIED: u64 = 16;

/// docs/spec/sync/peers.yaml, Keyrings
pub type Told = (u32, Vec<Tip>, bool);

/// docs/spec/sync/peers.yaml, Link
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(
    target_pointer_width = "64",
    expect(
        clippy::large_enum_variant,
        reason = "docs/engineering/shape.yaml, Types"
    )
)]
pub enum Message {
    /// docs/spec/sync/peers.yaml, Forked, Room
    Hello {
        vector: Vec<(Author, u32, [u8; 32])>,
        log: (u32, u32),
        first: u32,
    },
    /// docs/spec/sync/keys.yaml, Learned
    Delete { deletion: Deletion },
    /// docs/spec/sync/peers.yaml, Projected, Forked
    Frame {
        header: Header,
        signature: [u8; 64],
        writes: Option<Vec<Named>>,
    },
    /// docs/spec/sync/peers.yaml, Fingers
    Heads { heads: Vec<Head> },
    /// docs/spec/sync/peers.yaml, Fingers
    Acked,
    /// docs/spec/sync/peers.yaml, Link
    Take { author: Author, from: u32 },
    /// docs/spec/sync/peers.yaml, Forked
    Proof { proof: Box<Proof> },
    /// docs/spec/sync/peers.yaml, Forked
    Chain { headers: Vec<(Header, [u8; 64])> },
    /// docs/spec/sync/peers.yaml, Room, Keyrings
    Tips { tips: Vec<Tip>, reply: bool },
    /// docs/spec/sync/peers.yaml, Room, Keyrings
    Keys { records: Vec<Records> },
    /// docs/spec/sync/peers.yaml, Sent
    Undecided { records: Vec<FrameId> },
    /// docs/spec/sync/peers.yaml, Verdict, Signed
    Rejected {
        author: Author,
        turn: u32,
        verdict: Verdict,
    },
    /// docs/spec/sync/peers.yaml, Kept
    Holds {
        author: Author,
        turn: u32,
        units: Vec<u32>,
    },
    /// docs/spec/sync/peers.yaml, Carried
    Lane { up: bool },
    /// docs/spec/sync/peers.yaml, Carried
    Carried {
        replica: wire::Replica,
        push: Box<storage::push::Push>,
    },
}

/// docs/spec/storage/end.md, Failed
#[cold]
#[optimize(size)]
#[inline(never)]
pub(super) fn undecoded() -> StorageError {
    StorageError::corrupt(
        "a kept room frame",
        "a kept room frame does not decode".to_owned(),
    )
}

pub(super) fn header_bytes(header: &Header) -> Vec<u8> {
    let mut out = Writer::new();
    header.encode(&mut out);
    out.finish()
}

/// docs/spec/sync/peers.yaml, Projected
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

fn hello_encode(
    out: &mut Writer,
    vector: &[(Author, u32, [u8; 32])],
    (successions, length): (u32, u32),
    first: u32,
) {
    out.u64(HELLO);
    out.count(vector.len());
    for (author, turn, chain) in vector {
        author_encode(out, *author);
        out.u32(*turn);
        out.raw(chain);
    }
    out.u32(successions);
    out.u32(length);
    out.u32(first);
}

fn carried_encode(out: &mut Writer, replica: &wire::Replica, push: &storage::push::Push) {
    out.u64(CARRIED);
    out.raw(&replica.id);
    out.raw(&replica.root);
    out.option(replica.key.as_ref(), &mut |out, key| out.raw(key));
    push.encode(out);
}

impl Message {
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
        match self {
            Self::Hello { vector, log, first } => hello_encode(out, vector, *log, *first),
            Self::Delete { deletion } => {
                out.u64(DELETE);
                deletion.encode(out);
            }
            Self::Frame {
                header,
                signature,
                writes,
            } => {
                out.u64(FRAME);
                signed_encode(out, header, signature);
                out.option(writes.as_ref(), &mut |out, writes| {
                    out.count(writes.len());
                    for write in writes {
                        write.encode(out);
                    }
                });
            }
            Self::Heads { heads } => {
                out.u64(HEADS);
                out.count(heads.len());
                for head in heads {
                    out.u64(head.author);
                    out.u32(head.turn);
                }
            }
            Self::Acked => out.u64(ACKED),
            Self::Take { author, from } => {
                out.u64(TAKE);
                author_encode(out, *author);
                out.u32(*from);
            }
            Self::Proof { proof } => {
                out.u64(PROOF);
                signed_encode(out, &proof.first.0, &proof.first.1);
                signed_encode(out, &proof.second.0, &proof.second.1);
            }
            Self::Chain { headers } => {
                out.u64(CHAIN);
                out.count(headers.len());
                for (header, signature) in headers {
                    signed_encode(out, header, signature);
                }
            }
            Self::Tips { tips, reply } => {
                out.u64(TIPS);
                out.bool(*reply);
                wire::tips(out, tips);
            }
            Self::Keys { records } => {
                out.u64(KEYS);
                out.list(records, &mut |out, records| wire::keys(out, records));
            }
            Self::Undecided { records } => {
                out.u64(UNDECIDED);
                out.count(records.len());
                for record in records {
                    author_encode(out, record.author);
                    out.u32(record.turn);
                }
            }
            Self::Rejected {
                author,
                turn,
                verdict,
            } => {
                out.u64(REJECTED);
                author_encode(out, *author);
                out.u32(*turn);
                verdict.encode(out);
            }
            Self::Holds {
                author,
                turn,
                units,
            } => {
                out.u64(HOLDS);
                author_encode(out, *author);
                out.u32(*turn);
                Verdict::units(out, units);
            }
            Self::Lane { up } => {
                out.u64(LANE);
                out.bool(*up);
            }
            Self::Carried { replica, push } => carried_encode(out, replica, push),
        }
    }

    pub(super) fn decode(bytes: &[u8], room: &str) -> Result<Self, Refusal> {
        let mut input = Reader::new(bytes);
        let message = match input.tag(CARRIED + 1)? {
            HELLO => Self::Hello {
                vector: input.list(&mut |input| {
                    Ok((author_decode(input)?, input.u32()?, input.array::<32>()?))
                })?,
                log: (input.u32()?, input.u32()?),
                first: input.u32()?,
            },
            DELETE => Self::Delete {
                deletion: Deletion::decode(&mut input)?,
            },
            FRAME => {
                let (header, signature) = signed_decode(&mut input, room)?;
                let writes = input.option(&mut |input| input.list(&mut Named::decode))?;
                Self::Frame {
                    header,
                    signature,
                    writes,
                }
            }
            HEADS => Self::Heads {
                heads: input.list(&mut |input| {
                    Ok(Head {
                        author: input.u64()?,
                        turn: input.u32()?,
                    })
                })?,
            },
            ACKED => Self::Acked,
            TAKE => Self::Take {
                author: author_decode(&mut input)?,
                from: input.u32()?,
            },
            PROOF => Self::Proof {
                proof: Box::new(Proof {
                    first: signed_decode(&mut input, room)?,
                    second: signed_decode(&mut input, room)?,
                }),
            },
            TIPS => Self::Tips {
                reply: input.bool()?,
                tips: wire::decode_tips(&mut input)?,
            },
            KEYS => Self::Keys {
                records: input.list(&mut |input| wire::decode_keys(input))?,
            },
            UNDECIDED => Self::Undecided {
                records: input
                    .list(&mut |input| Ok(FrameId::new(author_decode(input)?, input.u32()?)))?,
            },
            REJECTED => Self::Rejected {
                author: author_decode(&mut input)?,
                turn: input.u32()?,
                verdict: Verdict::decode(&mut input)?,
            },
            CHAIN => Self::Chain {
                headers: input.list(&mut |input| signed_decode(input, room))?,
            },
            HOLDS => Self::Holds {
                author: author_decode(&mut input)?,
                turn: input.u32()?,
                units: input.list(&mut Reader::u32)?,
            },
            LANE => Self::Lane { up: input.bool()? },
            CARRIED => Self::Carried {
                replica: wire::Replica {
                    id: input.array::<16>()?,
                    root: input.array::<16>()?,
                    key: input.option(&mut |input| input.array::<32>())?,
                },
                push: Box::new(storage::push::Push::decode(&mut input)?),
            },
            _ => return Err(input.refusal_at(0, "a room message's tag")),
        };
        input.finish()?;
        Ok(message)
    }
}
