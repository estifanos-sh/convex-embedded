//! docs/spec/storage/durability.md, Marker

use std::collections::BTreeSet;

use sequence::room::{Author, FrameId, Header};
use value::{Digest, Domain, Hasher, Reader, Refusal, Writer};

use super::fork::Proof;
use super::named::Named;
use crate::error::StorageError;

/// docs/spec/storage/durability.md, Marker
pub const DELETED: u8 = 0;
/// docs/spec/sync/peers.yaml, Forked
pub const PROVED: u8 = 1;

/// docs/spec/sync/peers.yaml, Superseded
pub type Place = (String, String, String);

/// docs/spec/sync/peers.yaml, Withdrawn
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verdict {
    pub units: Vec<u32>,
    pub signature: [u8; 64],
}

impl Verdict {
    pub fn encode(&self, out: &mut Writer) {
        Self::units(out, &self.units);
        out.raw(&self.signature);
    }

    /// docs/spec/sync/peers.yaml, Listed
    pub fn units(out: &mut Writer, units: &[u32]) {
        out.list(units, &mut |out, op| out.u32(*op));
    }

    pub fn decode(input: &mut Reader<'_>) -> Result<Self, Refusal> {
        let at = input.at();
        let units = input.list(&mut Reader::u32)?;
        if units.is_empty() || !units.is_sorted_by(|before, after| before < after) {
            return Err(input.refusal_at(at, "a verdict's units in the frame's order"));
        }
        Ok(Self {
            units,
            signature: input.array::<64>()?,
        })
    }
}

/// docs/spec/sync/peers.yaml, Own, Unsigned
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Answer {
    #[default]
    Heard,
    Owed,
    /// docs/spec/sync/peers.yaml, Listed
    Unsigned(Vec<u32>),
}

/// docs/spec/storage/durability.md, Marker; docs/spec/sync/peers.yaml, Committed
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Kept {
    pub author: u64,
    pub turn: u32,
    pub frame: Option<Vec<u8>>,
    pub verdicts: Vec<Verdict>,
    pub answer: Answer,
}

/// docs/spec/storage/durability.md, Marker
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fact {
    pub kind: u8,
    pub key: Vec<u8>,
    pub entry: Option<Vec<u8>>,
}

/// docs/spec/storage/durability.md, Marker
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Keep {
    pub frames: Vec<Kept>,
    pub facts: Vec<Fact>,
}

impl Keep {
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.frames.is_empty() && self.facts.is_empty()
    }
}

/// docs/spec/sync/peers.yaml, Replaced
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Unswitched {
    pub rooms: std::collections::BTreeMap<String, Vec<(String, String)>>,
    pub unheld: Vec<(String, String)>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stored {
    pub frames: Vec<Kept>,
    pub facts: Vec<(u8, Vec<u8>)>,
}

impl Stored {
    #[must_use]
    pub const fn records(&self) -> usize {
        self.frames.len() + self.facts.len()
    }

    #[must_use]
    pub fn bytes(&self) -> usize {
        let frames: usize = self
            .frames
            .iter()
            .map(|kept| {
                kept.frame.as_ref().map_or_default(Vec::len)
                    + kept
                        .verdicts
                        .iter()
                        .map(|verdict| 64 + 4 * verdict.units.len())
                        .sum::<usize>()
            })
            .sum();
        let facts: usize = self.facts.iter().map(|(_, entry)| entry.len()).sum();
        frames + facts
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub(super) fn unread(refusal: Refusal) -> StorageError {
    StorageError::unread("a kept room frame", &refusal)
}

/// docs/spec/sync/peers.yaml, Room
#[must_use]
pub fn digest(room: &str, header: &[u8]) -> Digest {
    let mut hasher = Hasher::new(Domain::ROOM_FRAME);
    hasher.bytes(room.as_bytes()).bytes(header);
    hasher.finish()
}

/// docs/spec/sync/peers.yaml, Headed
pub fn signed_encode(out: &mut Writer, header: &Header, signature: &[u8; 64]) {
    let mut bytes = Writer::new();
    header.encode(&mut bytes);
    out.bytes(&bytes.finish());
    out.raw(signature);
}

/// docs/spec/storage/durability.md, Marker
pub(crate) fn framed(header: &Header, signature: &[u8; 64], writes: Option<&[Named]>) -> Vec<u8> {
    let mut out = Writer::new();
    signed_encode(&mut out, header, signature);
    out.option(writes.as_ref(), &mut |out, writes| {
        out.count(writes.len());
        for write in *writes {
            write.encode(out);
        }
    });
    out.finish()
}

/// docs/spec/sync/peers.yaml, Forked
pub(crate) fn proved(first: (&Header, &[u8; 64]), second: (&Header, &[u8; 64])) -> Vec<u8> {
    let mut out = Writer::new();
    signed_encode(&mut out, first.0, first.1);
    signed_encode(&mut out, second.0, second.1);
    out.finish()
}

/// docs/spec/sync/peers.yaml, Headed
pub fn signed_decode(input: &mut Reader<'_>, room: &str) -> Result<(Header, [u8; 64]), Refusal> {
    let bytes = input.slice()?;
    let header = Header::decode(bytes, digest(room, bytes))?;
    Ok((header, input.array::<64>()?))
}

/// docs/spec/storage/durability.md, Savepoint
pub type Restored = (BTreeSet<Author>, Vec<(FrameId, BTreeSet<u32>)>);

/// docs/spec/storage/durability.md, Marker
type Body = (Header, [u8; 64], Option<Vec<Named>>);

pub(super) fn body_decode(bytes: &[u8], room: &str) -> Result<Body, Refusal> {
    let mut input = Reader::new(bytes);
    let (header, signature) = signed_decode(&mut input, room)?;
    let writes = input.option(&mut |input| input.list(&mut Named::decode))?;
    input.finish()?;
    Ok((header, signature, writes))
}

/// docs/spec/sync/peers.yaml, Listed, Unsigned, Unmade
pub(crate) fn listed(
    frame: &[u8],
    room: &str,
    takes: &dyn Fn(&str, &str) -> bool,
) -> Result<Vec<u32>, StorageError> {
    let (_, _, writes) = body_decode(frame, room).map_err(unread)?;
    let writes = writes.unwrap_or_default();
    let mut named = BTreeSet::new();
    Ok(writes
        .iter()
        .enumerate()
        .filter(|(_, write)| takes(&write.table, &write.row))
        .filter(|(_, write)| {
            let field = write.own.then_some(write.field.as_str());
            named.insert((write.table.as_str(), write.row.as_str(), field))
        })
        .filter_map(|(op, _)| u32::try_from(op).ok())
        .collect())
}

pub(super) fn proof_decode(bytes: &[u8], room: &str) -> Result<Proof, Refusal> {
    let mut input = Reader::new(bytes);
    let first = signed_decode(&mut input, room)?;
    let second = signed_decode(&mut input, room)?;
    input.finish()?;
    Ok(Proof { first, second })
}
