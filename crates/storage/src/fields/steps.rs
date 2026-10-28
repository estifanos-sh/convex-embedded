use std::ops::{Bound, ControlFlow};

use sequence::v2::codec::Writers;
use sequence::v2::{self, Placing};
use sequence::Writer;
use value::{Reader, Refusal, Writer as Bytes};

use super::prefix::Prefix;
use super::writes::Writes;
use crate::error::StorageError;
use crate::keyspace::Keys;

#[cold]
#[inline(never)]
fn corrupt(refusal: &Refusal) -> StorageError {
    StorageError::Decode {
        expected: "a field's step",
        index: 0,
        got: refusal.to_string(),
    }
}

/// What one canonical entry did to the canonical version, as an open replays it.
#[derive(Clone, Debug)]
pub(crate) enum Item {
    /// Another writer's entry, applied by its ids at its seq; `owner` is the writer a Head entry
    /// was written for.
    Apply {
        seq: u64,
        owner: Option<Writer>,
        ops: Vec<v2::Op>,
    },
    /// This replica's own record, or a Head written for one, placed on its writer's branch, its
    /// ids minted from `minter`'s `clock`.
    Place {
        placing: Placing,
        minter: Writer,
        clock: u64,
        edits: Vec<v2::Edit>,
    },
}

/// One answer page's canonical step past the field's checkpoint (`[FieldSteps]…[version]`): its
/// entries as they changed the canonical version, then the expiry and purge at the replica's pin.
/// The checkpoint's pages and the steps past it are the canonical version, so a step writes what
/// its entries changed and not the pages they dirty; the pages are written once the steps since
/// the last checkpoint weigh as much as it did (`Meta::cost`).
#[derive(Clone, Debug, Default)]
pub(crate) struct Step {
    pub(crate) author: Option<Writer>,
    pub(crate) pin: u64,
    pub(crate) items: Vec<Item>,
}

impl Step {
    /// Its writers and ids one message's (`Writers`).
    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        let mut ids = Writers::default();
        out.option(self.author.as_ref(), &mut |out, author| {
            ids.writer(out, author);
        });
        out.u64(self.pin);
        out.count(self.items.len());
        for item in &self.items {
            match item {
                Item::Apply { seq, owner, ops } => {
                    out.byte(0);
                    out.u64(*seq);
                    out.option(owner.as_ref(), &mut |out, owner| {
                        ids.writer(out, owner);
                    });
                    out.count(ops.len());
                    for op in ops {
                        op.write(&mut out, &mut ids);
                    }
                }
                Item::Place {
                    placing,
                    minter,
                    clock,
                    edits,
                } => {
                    out.byte(1);
                    ids.writer(&mut out, &placing.writer);
                    out.u64(placing.base);
                    out.u64(placing.pin);
                    out.u64(placing.seq);
                    ids.writer(&mut out, minter);
                    out.u64(*clock);
                    out.count(edits.len());
                    for edit in edits {
                        edit.write(&mut out, &mut ids);
                    }
                }
            }
        }
        out.finish()
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let mut ids = Writers::default();
        let author = reader.option(&mut |reader| ids.read_writer(reader))?;
        let pin = reader.u64()?;
        let mut items = Vec::new();
        for _ in 0..reader.count()? {
            items.push(if reader.tag(2)? == 0 {
                let seq = reader.u64()?;
                let owner = reader.option(&mut |reader| ids.read_writer(reader))?;
                let mut ops = Vec::new();
                for _ in 0..reader.count()? {
                    ops.push(v2::Op::read(&mut reader, &mut ids)?);
                }
                Item::Apply { seq, owner, ops }
            } else {
                let placing = Placing {
                    writer: ids.read_writer(&mut reader)?,
                    base: reader.u64()?,
                    pin: reader.u64()?,
                    seq: reader.u64()?,
                    own: true,
                    names: true,
                };
                let minter = ids.read_writer(&mut reader)?;
                let clock = reader.u64()?;
                let mut edits = Vec::new();
                for _ in 0..reader.count()? {
                    edits.push(v2::Edit::read(&mut reader, &mut ids)?);
                }
                Item::Place {
                    placing,
                    minter,
                    clock,
                    edits,
                }
            });
        }
        reader.finish()?;
        Ok(Self { author, pin, items })
    }

    /// Log the step at `version`: its bytes, which the checkpoint law weighs.
    pub(crate) fn put(&self, prefix: &Prefix, staged: &mut Writes, version: u64) -> u64 {
        let bytes = self.encode();
        let weight = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        staged.put(Prefix::at(&prefix.steps, version), bytes);
        weight
    }

    /// The steps logged at versions `from + 1..=to`, in order.
    pub(crate) fn read(
        keys: &Keys<'_>,
        prefix: &Prefix,
        from: u64,
        to: u64,
    ) -> Result<Vec<Self>, StorageError> {
        let mut out = Vec::new();
        if to <= from {
            return Ok(out);
        }
        let mut failed = None;
        keys.visit(
            Bound::Excluded(Prefix::at(&prefix.steps, from).as_slice()),
            Bound::Included(Prefix::at(&prefix.steps, to).as_slice()),
            lsm::Order::Asc,
            usize::MAX,
            &mut |_, bytes| match Self::decode(bytes) {
                Ok(step) => {
                    out.push(step);
                    ControlFlow::Continue(())
                }
                Err(refusal) => {
                    failed = Some(corrupt(&refusal));
                    ControlFlow::Break(())
                }
            },
        )?;
        failed.map_or(Ok(out), Err)
    }

    /// Delete every step logged at or below `through`.
    pub(crate) fn clear(prefix: &Prefix, staged: &mut Writes, through: u64) {
        let end = through.checked_add(1).map_or_else(
            || Prefix::end(&prefix.steps),
            |past| Prefix::at(&prefix.steps, past),
        );
        staged.range(prefix.steps.clone(), end);
    }
}
