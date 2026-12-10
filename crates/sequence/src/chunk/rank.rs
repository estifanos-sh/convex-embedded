//! A room write's rank (docs/spec/sync/peers.yaml, Ranked; docs/spec/fields/conflicts.yaml,
//! Framed): every write of a room row stands in the room's order, `(era, depth, room author, room
//! turn)`, whatever order it commits in, under the room's principal, and every other write in
//! commit order. A keyed entry a framed reset wrote keeps that reset's rank as its floor; a framed
//! op of the same principal at or below the floor is no work, and only that principal's framed
//! resets move it (`lean/Embedded/RoomOrder.lean`, `held_agree`).
//!
//! ```text
//! rank = raw(principal 8) u32(successions) u32(removals) u64(depth) u32(account) u32(device)
//!        u32(turn) u32(op)
//! ```
//!
//! `packages/embedded/src/sequence/chunk/rank.ts` is the same.

use std::cmp::Ordering;

use value::{Domain, Hasher, Reader, Refusal, Writer as Bytes};

use crate::room;

/// The bytes of a principal's digest a rank names it by.
pub const PRINCIPAL: usize = 8;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Rank {
    pub principal: [u8; PRINCIPAL],
    /// The room write's order, its op index 0.
    pub room: room::Rank,
    /// The op's place among its record's ops in its container.
    pub op: u32,
}

impl Rank {
    /// The rank of a room record's first op, its frame's room rank `rank` under the room's
    /// principal ([`Self::roomed`]).
    #[must_use]
    pub const fn room(principal: [u8; PRINCIPAL], rank: room::Rank) -> Self {
        Self {
            principal,
            room: room::Rank { op: 0, ..rank },
            op: 0,
        }
    }

    /// The principal every write of the room `name` ranks under.
    #[must_use]
    pub fn roomed(name: &str) -> [u8; PRINCIPAL] {
        let mut digest = Hasher::new(Domain::ROOM_RANK);
        digest.bytes(name.as_bytes());
        let mut out = [0u8; PRINCIPAL];
        for (into, byte) in out.iter_mut().zip(digest.finish().iter()) {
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
        (self.room, self.op).cmp(&(other.room, other.op))
    }

    pub fn write(&self, out: &mut Bytes) {
        out.raw(&self.principal);
        out.u32(self.room.era.successions);
        out.u32(self.room.era.removals);
        out.u64(self.room.depth);
        out.u32(self.room.author.account);
        out.u32(self.room.author.device);
        out.u32(self.room.turn);
        out.u32(self.op);
    }

    pub fn read(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        let principal = reader.array::<PRINCIPAL>()?;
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
}
