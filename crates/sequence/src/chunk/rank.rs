//! A framed write's rank (docs/spec/fields/conflicts.yaml, Framed): one principal's session writes
//! stand in session order, whatever order they commit in, and every other write in commit order.
//! A keyed entry a framed reset wrote keeps that reset's rank as its floor; a framed op of the
//! same principal at or below the floor is no work, and only that principal's framed resets move
//! it.
//!
//! ```text
//! rank = raw(principal 8) u64(stamp) raw(writer 17) u64(counter) u32(op)
//! ```
//!
//! `packages/embedded/src/sequence/chunk/rank.ts` is the same.

use std::cmp::Ordering;

use value::{Reader, Refusal, Writer as Bytes};

use crate::id::{SAFE, WRITER, Writer};

/// The bytes of a principal's partition digest a rank names it by.
pub const PRINCIPAL: usize = 8;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Rank {
    pub principal: [u8; PRINCIPAL],
    /// The frame's Lamport stamp (docs/spec/sync/peers.yaml, Stamp).
    pub stamp: u64,
    /// The writer that signed the record.
    pub writer: Writer,
    pub counter: u64,
    /// The op's place among its record's ops in its container.
    pub op: u32,
}

impl Rank {
    /// The rank of a record's first op.
    #[must_use]
    pub const fn new(principal: [u8; PRINCIPAL], stamp: u64, writer: Writer, counter: u64) -> Self {
        Self {
            principal,
            stamp,
            writer,
            counter,
            op: 0,
        }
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
        (self.stamp, &self.writer.0, self.counter, self.op).cmp(&(
            other.stamp,
            &other.writer.0,
            other.counter,
            other.op,
        ))
    }

    pub fn write(&self, out: &mut Bytes) {
        out.raw(&self.principal);
        out.u64(self.stamp);
        out.raw(&self.writer.0);
        out.u64(self.counter);
        out.u32(self.op);
    }

    pub fn read(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        let principal = reader.array::<PRINCIPAL>()?;
        let at = reader.at();
        let stamp = reader.u64()?;
        if stamp > SAFE {
            return Err(reader.refusal_at(at, "a stamp within 2^53 - 1"));
        }
        let writer = Writer(reader.array::<WRITER>()?);
        let at = reader.at();
        let counter = reader.u64()?;
        if counter > SAFE {
            return Err(reader.refusal_at(at, "a counter within 2^53 - 1"));
        }
        Ok(Self {
            principal,
            stamp,
            writer,
            counter,
            op: reader.u32()?,
        })
    }
}
