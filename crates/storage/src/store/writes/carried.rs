//! docs/spec/storage/migration.md, Policy, Carried

use std::ops::ControlFlow;

use value::{DocId, Value};

use super::{Writes, unqueued};
use crate::error::StorageError;
use crate::keyspace::codec::{Field as _, Record as _};
use crate::keyspace::writes::{Effect, Partition, PendingWrites};
use crate::push::Image;
use crate::store::revision::Left;
use crate::types::write::{Failure, Record, Settled, Unreleased};
use crate::types::{CommitSeq, Rejection, RowChangeOp};

pub(in crate::store) type Placed = ((Partition, CommitSeq), Unreleased);

/// docs/spec/storage/migration.md, Carried
pub(in crate::store) enum Candidate {
    Shown,
    Rebuilt {
        row: Option<value::Object>,
        standing: Option<Stood>,
    },
}

/// docs/spec/storage/migration.md, Carried
pub(in crate::store) struct Stood {
    pub(in crate::store) seq: CommitSeq,
    pub(in crate::store) op: RowChangeOp,
    pub(in crate::store) time: f64,
    pub(in crate::store) fresh: bool,
}

/// docs/spec/storage/migration.md, Policy
pub(in crate::store) fn sealed(record: Box<Record>) -> Box<[u8]> {
    let mut envelope = Vec::new();
    Unreleased::Queued(record).encode(&mut envelope);
    envelope.into()
}

/// docs/spec/storage/migration.md, Policy
pub(in crate::store) fn unsealed(envelope: &[u8]) -> Result<Box<Record>, StorageError> {
    match Unreleased::decode(envelope)? {
        Unreleased::Queued(record) => Ok(record),
        _ => Err(unqueued()),
    }
}

impl Writes<'_, '_> {
    /// docs/spec/storage/migration.md, Units
    pub(in crate::store) fn walk(
        &self,
        after: Option<(Partition, CommitSeq)>,
    ) -> Result<Option<Placed>, StorageError> {
        self.txn.driver.keys(&mut |keys| {
            let mut found = None;
            keys.each_after::<PendingWrites, (Partition, CommitSeq)>(
                &|key| key,
                after.as_ref(),
                &mut |at, bytes| {
                    found = Some((at, Unreleased::decode(bytes)?));
                    Ok(ControlFlow::Break(()))
                },
            )?;
            Ok(found)
        })
    }

    pub(in crate::store) fn put(
        &self,
        (partition, seq): (Partition, CommitSeq),
        pending: &Unreleased,
    ) -> Result<(), StorageError> {
        self.txn.driver.keys(&mut |keys| {
            keys.put::<PendingWrites>(&(partition, seq), pending);
            Ok(())
        })
    }

    /// docs/spec/storage/migration.md, Carried
    pub(in crate::store) fn candidate(&self, doc: DocId) -> Result<Candidate, StorageError> {
        let effects = self.effects(doc)?;
        let (mut standing, mut cut, mut applied, mut fresh) = (None, false, false, false);
        for (seq, effect) in effects {
            match self.pending(seq)? {
                Some(Unreleased::Queued(record) | Unreleased::Refused { record, .. }) => {
                    fresh |= effect == Effect::Inserted;
                    standing = Some((seq, record));
                }
                Some(Unreleased::Cut { .. }) => cut = true,
                Some(Unreleased::Applied { .. }) => applied = true,
                None => {}
            }
        }
        if !cut && (standing.is_some() || !applied) || self.framed(doc)? {
            return Ok(Candidate::Shown);
        }
        if let Some((seq, mut record)) = standing {
            self.whole(&mut record.push)?;
            let (table, id) = self.names(doc)?;
            let time = record.push.mutation_time;
            let Some(image) = (record.push.after_images.into_iter())
                .find(|image| image.row() == (table.as_str(), id.as_str()))
            else {
                return Ok(Candidate::Shown);
            };
            let (row, op) = match image {
                Image::Value {
                    value: Value::Object(mut row),
                    creation_time,
                    ..
                } => {
                    row.insert("_id", Value::String(id));
                    row.insert("_creationTime", Value::Float64(creation_time));
                    (Some(row), RowChangeOp::Write)
                }
                Image::Value { .. } => return Err(unqueued()),
                Image::Deleted { .. } => (None, RowChangeOp::Delete),
            };
            return Ok(Candidate::Rebuilt {
                row,
                standing: Some(Stood {
                    seq,
                    op,
                    time,
                    fresh,
                }),
            });
        }
        let row = match self.copy(doc)? {
            Some(_) => self.advanced(doc)?,
            // docs/spec/storage/migration.md, Carried
            None if !cut => return Ok(Candidate::Shown),
            None => None,
        };
        Ok(Candidate::Rebuilt {
            row,
            standing: None,
        })
    }

    /// docs/spec/storage/migration.md, Policy
    pub(in crate::store) fn cuts(&self) -> Result<Vec<(String, CommitSeq)>, StorageError> {
        self.keys(&mut |keys, partition| {
            let mut cuts = Vec::new();
            keys.each::<PendingWrites, CommitSeq>(&|key| partition.put(key), &mut |seq, bytes| {
                if let Unreleased::Cut { envelope } = Unreleased::decode(bytes)? {
                    cuts.push((unsealed(&envelope)?.push.mutation_id, seq));
                }
                Ok(ControlFlow::Continue(()))
            })?;
            Ok(cuts)
        })
    }

    /// docs/spec/storage/migration.md, Policy
    pub(in crate::store) fn cut(
        &self,
        seq: CommitSeq,
        left: &Left,
        now_ms: i64,
    ) -> Result<(), StorageError> {
        let Some(Unreleased::Cut { envelope }) = self.pending(seq)? else {
            return Err(unqueued());
        };
        let record = unsealed(&envelope)?;
        let mutation_id = record.push.mutation_id.clone();
        let failure = Failure {
            rejection: Rejection::Rejected,
            reason: None,
            data: None,
        };
        let mut moved = super::settle::Moved::new();
        self.unrevised(&record.push, &[], now_ms, &mut moved)?;
        self.refuse(
            seq,
            *record,
            (&failure, left),
            (now_ms, &mut moved),
            &mut Settled::default(),
        )?;
        self.settled(&mutation_id)
    }
}
