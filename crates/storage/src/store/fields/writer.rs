//! docs/spec/fields/ids.yaml, Prefix

use sequence::Writer;

use crate::error::StorageError;
use crate::fields::Move;
use crate::store::Txn;
use crate::types::WriteBatch;

/// docs/spec/fields/ids.yaml, Prefix
pub(in crate::store) type Minted = (crate::fields::Replica, Writer);

impl Txn<'_> {
    pub(super) fn fields_identity(&self) -> std::sync::Arc<str> {
        #[cfg(feature = "counters")]
        let _identity = crate::Phase::enter("fields_identity");
        self.identity_key.read()
    }

    pub(crate) fn fields_replica(&self) -> Result<crate::fields::Replica, StorageError> {
        let identity = self.fields_identity();
        self.driver
            .keys(&mut |keys| keys.field_replica_read(&identity))
    }

    pub(super) fn fields_replica_write(
        &self,
        replica: &crate::fields::Replica,
    ) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        self.driver
            .keys(&mut |keys| keys.field_replica_write(&identity, replica))
    }

    /// docs/spec/fields/base.yaml, Landed
    pub(crate) fn fields_landed(&self) -> Result<u64, StorageError> {
        Ok(self.fields_replica()?.landed)
    }

    /// docs/spec/fields/base.yaml, Landed
    pub(in crate::store) fn fields_landed_next(&self) -> Result<u64, StorageError> {
        let mut replica = self.fields_replica()?;
        replica.landed += 1;
        self.fields_replica_write(&replica)?;
        Ok(replica.landed)
    }

    /// docs/spec/fields/base.yaml, Unwritten
    pub(in crate::store) fn fields_gone(&self, landing: u64) -> Result<(), StorageError> {
        let mut replica = self.fields_replica()?;
        if replica.gone < landing {
            replica.gone = landing;
            self.fields_replica_write(&replica)?;
        }
        Ok(())
    }

    /// docs/spec/sync/reclaim.yaml, Refused
    pub(crate) fn fields_reclaimed(&self, through: u64) -> Result<(), StorageError> {
        let mut replica = self.fields_replica()?;
        replica.reclaimed = Some(replica.reclaimed.map_or(through, |held| held.max(through)));
        self.fields_replica_write(&replica)
    }

    pub(in crate::store) fn fields_writer(&self) -> Result<Minted, StorageError> {
        let mut replica = self.fields_replica()?;
        if let Some(writer) = replica.writer {
            return Ok((replica, writer));
        }
        let writer = self.replica_own()?.writer();
        replica.writer = Some(writer);
        replica.clock = 1;
        Ok((replica, writer))
    }

    /// docs/spec/fields/ids.yaml, Prefix
    pub(crate) fn fields_minting(&self) -> Result<([u8; 8], u64), StorageError> {
        let (replica, writer) = self.fields_writer()?;
        Ok((writer.prefix(), replica.rows))
    }

    /// docs/spec/fields/ids.yaml, Prefix
    pub(crate) fn fields_minted(&self, batch: &WriteBatch<'_>) -> Result<Minted, StorageError> {
        let (mut replica, writer) = self.fields_writer()?;
        let prefix = writer.prefix();
        let mut rows = replica.rows;
        let ids = batch
            .doc_writes
            .iter()
            .filter(|write| write.insert)
            .map(|write| write.id.as_str())
            .chain(batch.id_mappings.iter().map(|map| map.local_id.as_str()))
            .chain(batch.schedules.iter().map(|job| job.job_id.as_str()));
        for id in ids {
            if let Some(minted) = value::Minted::decode(id)
                && minted.bits[..8] == prefix
            {
                let mut counter = [0u8; 8];
                counter.copy_from_slice(&minted.bits[8..]);
                rows = rows.max(u64::from_be_bytes(counter).saturating_add(1));
            }
        }
        if rows != replica.rows {
            replica.rows = rows;
            self.fields_replica_write(&replica)?;
        }
        Ok((replica, writer))
    }

    #[cfg(feature = "counters")]
    pub(crate) fn fields_counters(&self) -> Result<(u64, u64), StorageError> {
        let (replica, _) = self.fields_writer()?;
        Ok((replica.next, replica.clock))
    }

    #[cfg(feature = "counters")]
    pub(crate) fn fields_seed(&self, next: u64, clock: u64) -> Result<(), StorageError> {
        let (mut replica, _) = self.fields_writer()?;
        replica.next = next;
        replica.clock = clock;
        self.fields_replica_write(&replica)
    }

    /// docs/spec/sync/reclaim.yaml, Rotate
    pub(crate) fn fields_rotate(&self, to: Writer) -> Result<(), StorageError> {
        let mut replica = self.fields_replica()?;
        let Some(from) = replica.writer else {
            replica.writer = Some(to);
            replica.clock = 1;
            replica.rows = 0;
            self.fields_replica_write(&replica)?;
            return Ok(());
        };
        let mut next = 0;
        let first = self.writes().renew(&mut |push| {
            push.counter = next;
            next += 1;
        })?;
        replica.writer = Some(to);
        replica.rows = 0;
        replica.moved = first.map(|counter| Move {
            writer: to,
            from: counter,
            succeeds: from,
        });
        (replica.base, replica.next) = (replica.base + first.unwrap_or(replica.next), next);
        replica.reclaimed = None;
        self.fields_replica_write(&replica)
    }

    /// docs/spec/mutations/admission.yaml, Clock
    pub(crate) fn fields_reclock(&self, counter: u64, clock: u64) -> Result<(), StorageError> {
        let mut replica = self.fields_replica()?;
        if replica.writer.is_none() {
            return Ok(());
        }
        let mut next = clock;
        self.writes().renew(&mut |push| {
            if push.counter >= counter {
                push.clock = i64::try_from(next).unwrap_or(i64::MAX);
                next += u64::try_from(push.minted).unwrap_or(0);
            }
        })?;
        replica.clock = next;
        self.fields_replica_write(&replica)
    }
}
