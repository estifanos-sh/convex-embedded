//! A framed write's rank (docs/spec/fields/conflicts.yaml, Framed): one principal's session writes
//! stand in session order, whatever order they commit in, and every other write in commit order.
//! A keyed entry a framed reset wrote keeps that reset's rank as its floor; a framed op of the
//! same principal at or below the floor is no work, and only that principal's framed resets move
//! it. A stamp tie breaks on the frame's chain, never its writer or counter, which a rotation
//! moves (`lean/Embedded/Register.lean`, `rotation_agrees`).
//!
//! ```text
//! rank = raw(principal 8) u64(stamp) raw(chain 8) u32(op)
//! ```
//!
//! `packages/embedded/src/sequence/chunk/rank.ts` is the same.

use std::cmp::Ordering;

use value::{Domain, Hasher, Reader, Refusal, Writer as Bytes};

use crate::id::SAFE;
use crate::room;

/// The bytes of a principal's partition digest a rank names it by.
pub const PRINCIPAL: usize = 8;

/// The bytes of an author's session chain through a frame (docs/spec/sync/peers.yaml, Chain).
pub const CHAIN: usize = 8;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Rank {
    pub principal: [u8; PRINCIPAL],
    /// The frame's Lamport stamp (docs/spec/sync/peers.yaml, Stamp).
    pub stamp: u64,
    /// The author's session chain through the frame (docs/spec/sync/peers.yaml, Chain).
    pub chain: [u8; CHAIN],
    /// docs/spec/sync/peers.yaml, Ranked: a room write's order, its op index 0, in place of the
    /// stamp and chain, both 0 under it; none for a session's.
    pub room: Option<room::Rank>,
    /// The op's place among its record's ops in its container.
    pub op: u32,
}

impl Rank {
    /// The rank of a record's first op.
    #[must_use]
    pub const fn new(principal: [u8; PRINCIPAL], stamp: u64, chain: [u8; CHAIN]) -> Self {
        Self {
            principal,
            stamp,
            chain,
            room: None,
            op: 0,
        }
    }

    /// docs/spec/sync/peers.yaml, Ranked: the rank of a room record's first op, its frame's room
    /// rank `rank` under the room's principal ([`Self::roomed`]).
    #[must_use]
    pub const fn room(principal: [u8; PRINCIPAL], rank: room::Rank) -> Self {
        Self {
            principal,
            stamp: 0,
            chain: [0; CHAIN],
            room: Some(room::Rank { op: 0, ..rank }),
            op: 0,
        }
    }

    /// The principal every write of the room `name` ranks under: no partition's, so a room
    /// row's floor stands for every session principal as another principal's does.
    #[must_use]
    pub fn roomed(name: &str) -> [u8; PRINCIPAL] {
        let mut digest = Hasher::new(Domain::ROOM_RANK);
        digest.bytes(name.as_bytes());
        Self::principal(&digest.finish())
    }

    /// The rank a collected floor of `principal` keeps: below every framed op, each stamped from
    /// 1, so it still stands for every other principal (docs/spec/fields/conflicts.yaml, Front).
    #[must_use]
    pub const fn held(principal: [u8; PRINCIPAL]) -> Self {
        Self::new(principal, 0, [0; CHAIN])
    }

    /// A principal's rank bytes from its partition key's digest.
    #[must_use]
    pub fn principal(digest: &[u8]) -> [u8; PRINCIPAL] {
        let mut out = [0u8; PRINCIPAL];
        for (into, byte) in out.iter_mut().zip(digest) {
            *into = *byte;
        }
        out
    }

    /// The same record's rank at its op `op`.
    #[must_use]
    pub const fn at(self, op: u32) -> Self {
        Self { op, ..self }
    }

    /// Whether an op of this rank stands over `floor`: always for another principal's floor, and
    /// for the same principal's only past it.
    #[must_use]
    pub fn admits(&self, floor: Option<&Self>) -> bool {
        floor.is_none_or(|floor| {
            floor.principal != self.principal || self.order(floor) == Ordering::Greater
        })
    }

    /// Whether a framed reset of this rank sets the floor where `floor` stands: where none
    /// stands, and over its own principal's. Every other write leaves a floor standing, so a
    /// write its principal superseded is never brought back by a write between them.
    #[must_use]
    pub fn moves(&self, floor: Option<&Self>) -> bool {
        floor.is_none_or(|floor| floor.principal == self.principal)
    }

    fn order(&self, other: &Self) -> Ordering {
        (self.stamp, self.chain, self.room, self.op).cmp(&(
            other.stamp,
            other.chain,
            other.room,
            other.op,
        ))
    }

    pub fn write(&self, out: &mut Bytes) {
        out.raw(&self.principal);
        match &self.room {
            None => {
                out.byte(0);
                out.u64(self.stamp);
                out.raw(&self.chain);
            }
            Some(room) => {
                out.byte(1);
                out.u32(room.era.successions);
                out.u32(room.era.removals);
                out.u64(room.depth);
                out.u32(room.author.account);
                out.u32(room.author.device);
                out.u32(room.turn);
            }
        }
        out.u32(self.op);
    }

    pub fn read(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        let principal = reader.array::<PRINCIPAL>()?;
        let at = reader.at();
        match reader.byte()? {
            0 => {
                let at = reader.at();
                let stamp = reader.u64()?;
                if stamp > SAFE {
                    return Err(reader.refusal_at(at, "a stamp within 2^53 - 1"));
                }
                Ok(Self {
                    principal,
                    stamp,
                    chain: reader.array::<CHAIN>()?,
                    room: None,
                    op: reader.u32()?,
                })
            }
            1 => {
                let era = room::Era {
                    successions: reader.u32()?,
                    removals: reader.u32()?,
                };
                let depth = reader.u64()?;
                let author = room::Author {
                    account: reader.u32()?,
                    device: reader.u32()?,
                };
                let turn = reader.u32()?;
                Ok(Self {
                    op: reader.u32()?,
                    ..Self::room(
                        principal,
                        room::Rank {
                            era,
                            depth,
                            author,
                            turn,
                            op: 0,
                        },
                    )
                })
            }
            _ => Err(reader.refusal_at(at, "a rank's form")),
        }
    }
}
