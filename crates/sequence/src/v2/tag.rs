//! A placement's tag and an override's target (architecture v2 §3.1).

use crate::id::Id;

/// Where an entry placed something: its seq, and the op's index within the entry. Tags compare
/// whole, seq first.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Tag {
    pub seq: u64,
    pub op: u32,
}

impl Tag {
    #[must_use]
    pub const fn new(seq: u64, op: u32) -> Self {
        Self { seq, op }
    }

    /// `u64(seq) u32(op)`.
    pub fn write(&self, out: &mut value::Writer) {
        out.u64(self.seq);
        out.u32(self.op);
    }

    pub fn read(reader: &mut value::Reader<'_>) -> Result<Self, value::Refusal> {
        Ok(Self::new(reader.u64()?, reader.u32()?))
    }
}

/// An override: where its author's branch holds a run that the shared order places elsewhere,
/// at the container's start or right after a placement.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Under {
    Start,
    After(Id),
}
