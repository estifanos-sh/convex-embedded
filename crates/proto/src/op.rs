//! What travels: a record's changes, positional at the version it was authored against
//! (protocol §3.1), and a canonical entry's ops, positional at the canonical state before each and
//! carrying the ids they expect and mint (§3.3).

use value::{Reader, Refusal, Writer as Bytes};

use crate::id::{Scalar, Writer, WRITER};

/// One change of a record, in scalars, against the state the changes before it left. The
/// record's inserts mint its writer's clock from the record's `clock`, in order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Change {
    Delete { rank: u32, len: u32 },
    Insert { rank: u32, text: String },
}

/// A device's write of one text field: its counter, the canonical seq `S` it stands on, the
/// first clock its inserts mint, and the changes its handler's write compiles to against that base
/// and the device's earlier records.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Record {
    pub counter: u64,
    pub base: u64,
    pub clock: u64,
    pub changes: Vec<Change>,
}

/// One canonical op, checked against the ids it expects before it applies.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Op {
    Delete {
        rank: u32,
        len: u32,
        first: Scalar,
    },
    Insert {
        rank: u32,
        left: Option<Scalar>,
        first: Scalar,
        text: String,
    },
}

/// One canonical entry: its seq, the group it names, the visible root after it, and its ops.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    pub seq: u64,
    pub writer: Writer,
    pub counter: u64,
    pub root: [u8; 32],
    pub ops: Vec<Op>,
}

impl Change {
    /// The changes' bytes alone: what the deployment's compile must reproduce (model A).
    #[must_use]
    pub fn encode(changes: &[Self]) -> Vec<u8> {
        let mut out = Bytes::new();
        Self::write(changes, &mut out);
        out.finish()
    }

    fn write(changes: &[Self], out: &mut Bytes) {
        out.count(changes.len());
        for change in changes {
            match change {
                Self::Delete { rank, len } => {
                    out.byte(0);
                    out.u32(*rank);
                    out.u32(*len);
                }
                Self::Insert { rank, text } => {
                    out.byte(1);
                    out.u32(*rank);
                    out.str(text);
                }
            }
        }
    }

    fn read(reader: &mut Reader<'_>) -> Result<Vec<Self>, Refusal> {
        let count = reader.count()?;
        let mut changes = Vec::with_capacity(count.min(256));
        for _ in 0..count {
            changes.push(match reader.tag(2)? {
                0 => Self::Delete {
                    rank: reader.u32()?,
                    len: reader.u32()?,
                },
                _ => Self::Insert {
                    rank: reader.u32()?,
                    text: reader.str()?,
                },
            });
        }
        Ok(changes)
    }
}

impl Record {
    /// The scalars the record's inserts mint.
    #[must_use]
    pub fn minted(&self) -> u64 {
        self.changes
            .iter()
            .map(|change| match change {
                Change::Insert { text, .. } => text.chars().count() as u64,
                Change::Delete { .. } => 0,
            })
            .sum()
    }

    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        out.u64(self.counter);
        out.u64(self.base);
        out.u64(self.clock);
        Change::write(&self.changes, &mut out);
        out.finish()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let record = Self {
            counter: reader.u64()?,
            base: reader.u64()?,
            clock: reader.u64()?,
            changes: Change::read(&mut reader)?,
        };
        reader.finish()?;
        Ok(record)
    }
}

fn scalar(reader: &mut Reader<'_>) -> Result<Scalar, Refusal> {
    let at = reader.at();
    let bytes = reader.slice()?;
    Scalar::decode(bytes).ok_or_else(|| reader.refusal_at(at, "a scalar id"))
}

impl Entry {
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        out.u64(self.seq);
        out.bytes(&self.writer.0);
        out.u64(self.counter);
        out.bytes(&self.root);
        out.count(self.ops.len());
        for op in &self.ops {
            match op {
                Op::Delete { rank, len, first } => {
                    out.byte(0);
                    out.u32(*rank);
                    out.u32(*len);
                    out.bytes(&first.bytes());
                }
                Op::Insert {
                    rank,
                    left,
                    first,
                    text,
                } => {
                    out.byte(1);
                    out.u32(*rank);
                    out.option(left.as_ref(), &mut |out, left| out.bytes(&left.bytes()));
                    out.bytes(&first.bytes());
                    out.str(text);
                }
            }
        }
        out.finish()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let seq = reader.u64()?;
        let at = reader.at();
        let writer = reader.slice()?;
        let writer = Writer(
            writer
                .try_into()
                .map_err(|_| reader.refusal_at(at, "a writer"))?,
        );
        debug_assert_eq!(writer.0.len(), WRITER);
        let counter = reader.u64()?;
        let at = reader.at();
        let root: [u8; 32] = reader
            .slice()?
            .try_into()
            .map_err(|_| reader.refusal_at(at, "a root"))?;
        let count = reader.count()?;
        let mut ops = Vec::with_capacity(count.min(256));
        for _ in 0..count {
            ops.push(if reader.tag(2)? == 0 {
                Op::Delete {
                    rank: reader.u32()?,
                    len: reader.u32()?,
                    first: scalar(&mut reader)?,
                }
            } else {
                let rank = reader.u32()?;
                let left = reader.option(&mut |reader| scalar(reader))?;
                Op::Insert {
                    rank,
                    left,
                    first: scalar(&mut reader)?,
                    text: reader.str()?,
                }
            });
        }
        reader.finish()?;
        Ok(Self {
            seq,
            writer,
            counter,
            root,
            ops,
        })
    }
}
