use std::collections::BTreeSet;

use sequence::Writer;
use value::Hex;

use crate::keyspace::counts::Count;
use crate::keyspace::fields::Place;
use crate::keyspace::replicas::ReplicaRecord;
use crate::keyspace::table::{Entries, Table};
use crate::types::{IdMapping, IdMappingContent, OriginKind};

use super::{REMOTE_PUSH_ENVELOPE_PREFIX, StorageError, Txn};

/// What a clear keeps of a partition whose queue holds pushes: the queue, what its records are
/// sent and settled from, and the last counter it holds, which the replica answers under before
/// it rotates (docs/spec/sync/auth/partitions.yaml, Clear).
pub(super) struct Deferred {
    entries: Entries,
    mappings: Vec<IdMapping>,
    queued: usize,
    through: u64,
}

impl Txn<'_> {
    pub(super) fn read_replica_for_identity(
        &self,
        identity_key: &str,
    ) -> Result<Option<ReplicaRecord>, StorageError> {
        self.driver
            .keys(&mut |keys| keys.replica_read(identity_key))
    }

    pub(super) fn write_replica_for_identity(
        &self,
        identity_key: &str,
        replica: ReplicaRecord,
    ) -> Result<(), StorageError> {
        self.driver.keys(&mut |keys| {
            keys.replica_write(identity_key, &replica)?;
            Ok(())
        })
    }

    pub(super) fn ensure_replica_for_identity(
        &self,
        identity_key: &str,
    ) -> Result<ReplicaRecord, StorageError> {
        if let Some(replica) = self.read_replica_for_identity(identity_key)? {
            return Ok(replica);
        }
        let id = self.store().entropy.lock().uuid();
        let replica = ReplicaRecord { id, root: id };
        self.write_replica_for_identity(identity_key, replica)?;
        Ok(replica)
    }

    /// A fresh id for this identity's replica, under the root it keeps, in one transaction with
    /// what follows from it: the replica it left is retired, so the deployment is told to release
    /// its pages and pins, and the replica's records go again under the fresh id's writer
    /// (`fields_rotate`).
    pub(super) fn replica_rotate(&self) -> Result<[u8; 16], StorageError> {
        let id = self.store().entropy.lock().uuid();
        let identity_key = self.identity_key.read();
        self.atomic(|| {
            let root = match self.read_replica_for_identity(&identity_key)? {
                Some(left) => {
                    self.driver.keys(&mut |keys| {
                        keys.retired_write(&identity_key, &left.id)?;
                        Ok(())
                    })?;
                    left.root
                }
                None => id,
            };
            self.write_replica_for_identity(&identity_key, ReplicaRecord { id, root })?;
            self.fields_rotate(Writer::replica(&Hex::encode(&id)))
        })?;
        *self.store().replica_id.lock() = Some(id);
        Ok(id)
    }

    /// What a clear of `identity` keeps for its queue to settle under the replica it holds, none
    /// when the queue holds no push: its watermarks and envelopes, the field replica its counters
    /// run in, the held state of each field a queued record writes, and the mappings of the
    /// minted ids the queue names, without the heads the clear drops with their rows.
    pub(super) fn replica_deferred(
        &self,
        identity: &str,
    ) -> Result<Option<Deferred>, StorageError> {
        let watermarks = self
            .driver
            .keys(&mut |keys| keys.remote_queued(identity, None, usize::MAX))?;
        if watermarks.is_empty() {
            return Ok(None);
        }
        let mut through = 0;
        let mut places = BTreeSet::new();
        let mut rows = BTreeSet::new();
        for watermark in &watermarks {
            let Some(id) = watermark.strip_prefix(REMOTE_PUSH_ENVELOPE_PREFIX) else {
                continue;
            };
            let push = self.queued_push_held(id)?.ok_or_else(unenveloped)?;
            through = through.max(u64::try_from(push.counter).unwrap_or(0));
            for held in push.held {
                rows.insert((held.table.clone(), held.row_id.clone()));
                places.insert((held.table, held.row_id, held.name));
            }
            rows.extend(
                push.inserts
                    .into_iter()
                    .map(|insert| (insert.table, insert.local_id)),
            );
        }
        let generation = self.driver.generation();
        let (entries, mappings) = self.driver.keys(&mut |keys| {
            let mut entries = Vec::new();
            for table in [Table::Remote, Table::RemoteEnvelopes, Table::FieldReplica] {
                entries.extend(keys.entries_under(&keys.scoped(table, identity)?)?);
            }
            for kind in [
                OriginKind::PushEnvelope,
                OriginKind::QueuedBase,
                OriginKind::QueuedRuntimes,
                OriginKind::PushAuthor,
            ] {
                entries.extend(keys.origin_entries(generation, identity, kind as i64)?);
            }
            for (table, row, field) in &places {
                let place = Place {
                    identity,
                    table,
                    row,
                    field,
                };
                for held in [
                    Table::FieldHeld,
                    Table::FieldHeldDocs,
                    Table::FieldHeldRecords,
                ] {
                    entries.extend(keys.entries_under(&keys.place(held, place)?)?);
                }
            }
            let mut mappings = Vec::new();
            for (table, row) in &rows {
                if let Some(mapping) = keys.id_mapping_read(identity, table, row)?
                    && match &mapping.mapping {
                        IdMappingContent::Local => true,
                        IdMappingContent::Mapped { convex_id } => *convex_id != mapping.local_id,
                        IdMappingContent::Deleted { .. } => false,
                    }
                {
                    mappings.push(mapping);
                }
            }
            Ok((entries, mappings))
        })?;
        Ok(Some(Deferred {
            entries,
            mappings,
            queued: watermarks.len(),
            through,
        }))
    }

    /// Writes back what [`Self::replica_deferred`] kept, once the clear took the partition, and
    /// marks the replica reclaimed through the queue's last counter, so its records go under it
    /// until answered and then it rotates (docs/spec/sync/reclaim.yaml, Settled, Rotate).
    pub(super) fn replica_defer(
        &self,
        identity: &str,
        deferred: Deferred,
    ) -> Result<(), StorageError> {
        let Deferred {
            entries,
            mappings,
            queued,
            through,
        } = deferred;
        let mut entries = Some(entries);
        self.driver.keys(&mut |keys| {
            for (key, value) in entries.take().into_iter().flatten() {
                keys.write(key, value);
            }
            keys.count_add(
                identity,
                Count::Envelopes,
                i64::try_from(queued).unwrap_or(i64::MAX),
            )?;
            for mapping in &mappings {
                keys.id_mapping_write(identity, mapping)?;
            }
            Ok(())
        })?;
        self.fields_reclaimed(through)
    }

    pub(super) fn replica_id(&self) -> Result<[u8; 16], StorageError> {
        let held = *self.store().replica_id.lock();
        if let Some(replica_id) = held {
            return Ok(replica_id);
        }
        let replica = self.ensure_replica_for_identity(&self.identity_key.read())?;
        *self.store().replica_id.lock() = Some(replica.id);
        Ok(replica.id)
    }

    pub(super) fn replica_root(&self) -> Result<[u8; 16], StorageError> {
        Ok(self
            .ensure_replica_for_identity(&self.identity_key.read())?
            .root)
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unenveloped() -> StorageError {
    StorageError::IncompatibleStore("a queued push names no envelope".to_owned())
}
