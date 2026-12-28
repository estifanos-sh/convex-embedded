//! docs/spec/sync/peers.yaml, Folded; docs/spec/fields/conflicts.yaml, Framed

use std::cmp::Ordering;

use value::{Domain, Hasher, Reader, Refusal, Writer as Bytes};

use crate::room;

pub const PRINCIPAL: usize = 8;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Rank {
    pub principal: [u8; PRINCIPAL],
    pub room: room::Rank,
    pub op: u32,
}

impl Rank {
    #[must_use]
    pub const fn room(principal: [u8; PRINCIPAL], rank: room::Rank) -> Self {
        Self {
            principal,
            room: room::Rank { op: 0, ..rank },
            op: 0,
        }
    }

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

    #[must_use]
    pub const fn at(self, op: u32) -> Self {
        Self { op, ..self }
    }

    #[must_use]
    pub fn admits(&self, floor: Option<&Self>) -> bool {
        floor.is_none_or(|floor| {
            floor.principal != self.principal || self.order(floor) == Ordering::Greater
        })
    }

    #[must_use]
    pub fn moves(&self, floor: Option<&Self>) -> bool {
        floor.is_none_or(|floor| floor.principal == self.principal)
    }

    /// docs/spec/fields/conflicts.yaml, Framed
    #[must_use]
    pub fn covers(&self, floor: Option<&Self>) -> bool {
        self.standing(floor) <= self.standing(Some(self))
    }

    /// docs/spec/fields/conflicts.yaml, Framed
    #[must_use]
    pub fn standing(&self, floor: Option<&Self>) -> Option<(room::Rank, u32)> {
        floor
            .filter(|floor| floor.principal == self.principal)
            .map(|floor| (floor.room, floor.op))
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
