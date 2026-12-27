use super::step::{At, Ran};
use crate::keyspace::names::Kind;
use crate::keyspace::record::{Record, Values};
use crate::keyspace::writes::Partition;
use crate::store::writes::carried::sealed;
use crate::store::{StorageError, Txn};
use crate::types::{CommitSeq, Unreleased};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct QueuePolicyCursor {
    pub after: Option<(Partition, CommitSeq)>,
    /// docs/spec/storage/migration.md, Policy
    pub cutting: Option<Partition>,
}

impl QueuePolicyCursor {
    #[must_use]
    pub(crate) fn encode(&self) -> Vec<u8> {
        let int = |value: u64| value.cast_signed();
        Record::default()
            .opt_int(self.after.map(|(partition, _)| int(partition)))
            .opt_int(self.after.map(|(_, seq)| int(seq)))
            .opt_int(self.cutting.map(int))
            .into_bytes()
    }

    fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        let partition = values.opt_int()?.map(i64::cast_unsigned);
        let seq = values.opt_int()?.map(i64::cast_unsigned);
        let cutting = values.opt_int()?.map(i64::cast_unsigned);
        values.end()?;
        Ok(Self {
            after: partition.zip(seq),
            cutting,
        })
    }
}

impl Txn<'_> {
    /// docs/spec/storage/migration.md, Policy
    pub(super) fn queue_policy_entry(&self, unit: &At<'_>) -> Result<Ran, StorageError> {
        let cursor = unit.cursor.map(QueuePolicyCursor::decode).transpose()?;
        let mut cursor = cursor.unwrap_or_default();
        self.under(unit.generation, &mut || {
            let Some((at, pending)) = self.writes().walk(cursor.after)? else {
                return Ok(Ran {
                    cursor: None,
                    records: 0,
                });
            };
            let (partition, _) = at;
            match pending {
                Unreleased::Queued(record) | Unreleased::Refused { record, .. } => {
                    let cut = cursor.cutting == Some(partition) || {
                        let identity = self
                            .driver
                            .keys(&mut |keys| keys.named(Kind::Identity, partition))?;
                        let mut push = record.push.clone();
                        self.queued_read(unit.generation, &identity, &mut push)?;
                        !unit.target.admits(&push, &self.owned())?
                    };
                    if cut {
                        cursor.cutting = Some(partition);
                        let envelope = sealed(record);
                        self.writes().put(at, &Unreleased::Cut { envelope })?;
                    }
                }
                Unreleased::Cut { .. } => cursor.cutting = Some(partition),
                Unreleased::Applied { .. } => {}
            }
            cursor.after = Some(at);
            Ok(Ran {
                cursor: Some(cursor.encode()),
                records: 1,
            })
        })
    }
}
