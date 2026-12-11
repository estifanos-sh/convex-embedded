use std::collections::BTreeSet;

use sequence::Writer;
use value::Hex;

use crate::keyspace::counts::Count;
use crate::keyspace::fields::Place;
use crate::keyspace::replicas::{ReplicaRecord, Retired};
use crate::keyspace::table::{Entries, Table};
use crate::types::{IdMap, IdMappingContent, OriginKind};

use super::views::remote::missing_envelope;
use super::{StorageError, Txn};

/// What a clear keeps of a partition whose queue holds pushes: the queue, what its records are
/// sent and settled from, and the last counter it holds, which the replica answers under before
/// it rotates (docs/spec/sync/auth/partitions.yaml, Clear).
pub(super) struct Deferred {
    entries: Entries,
    mappings: Vec<IdMap>,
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
        replica: &ReplicaRecord,
    ) -> Result<(), StorageError> {
        self.driver.keys(&mut |keys| {
            keys.replica_write(identity_key, replica)?;
            Ok(())
        })
    }

    /// This identity's replica, minted at its first need; with `open`, the store's first reading
    /// of it since it opened or moved to the identity, a fresh writer drawn where it holds its
    /// marker (docs/spec/sync/reclaim.yaml, Fresh).
    pub(super) fn ensure_replica_for_identity(
        &self,
        identity_key: &str,
        open: bool,
    ) -> Result<ReplicaRecord, StorageError> {
        if let Some(replica) = self.read_replica_for_identity(identity_key)? {
            if !open {
                return Ok(replica);
            }
            let mut replica = if replica.marker {
                self.replica_fresh(identity_key, replica)?
            } else {
                replica
            };
            if self.replica_left(identity_key, &mut replica)? {
                self.write_replica_for_identity(identity_key, &replica)?;
            }
            return Ok(replica);
        }
        let id = self.store().entropy.lock().uuid();
        let replica = ReplicaRecord::new(id, id);
        self.write_replica_for_identity(identity_key, &replica)?;
        Ok(replica)
    }

    /// docs/spec/sync/reclaim.yaml, Fresh: the replica opened with its marker set, so records it
    /// sent a power cut may have taken back, and it takes a fresh writer under its root before
    /// anything is written, landed or sent under it. Its queued records keep the writer they were
    /// minted under, which retires through the last of them; the fresh writer counts from 0 and
    /// nothing is moved. Nothing was sent under it, so the draw needs no fence: a cut that takes
    /// it back leaves the marker set and the next open draws another.
    fn replica_fresh(
        &self,
        identity: &str,
        mut replica: ReplicaRecord,
    ) -> Result<ReplicaRecord, StorageError> {
        let id = self.store().entropy.lock().uuid();
        let fresh = Writer::replica(&Hex::encode(&id));
        self.driver.keys(&mut |keys| {
            let through = keys.remote_seq_high(identity)?;
            let mut fields = keys.field_replica_read(identity)?;
            replica.retired.push(Retired {
                id: replica.id,
                through,
                sealed: false,
                draw: fields.draw,
                from: fields.base - fields.drawn,
            });
            replica.id = id;
            replica.marker = false;
            keys.replica_write(identity, &replica)?;
            fields.redraw();
            fields.writer = Some(fresh);
            fields.next = 0;
            fields.clock = 1;
            fields.reclaimed = None;
            fields.from = None;
            keys.field_replica_write(identity, &fields)
        })?;
        self.store().fields.lock().clear();
        Ok(replica)
    }

    /// docs/spec/sync/keys.yaml, Slot
    pub(super) fn replica_found(
        &self,
        principal: &str,
        predecessors: &[crate::keyspace::keyrings::KeyringPredecessor],
    ) -> Result<bool, StorageError> {
        for predecessor in predecessors {
            if !self
                .driver
                .keys(&mut |keys| keys.keyrings_predecessor_held(principal, &predecessor.device))?
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// docs/spec/sync/reclaim.yaml, Copies
    pub(super) fn replica_restored(&self) -> Result<Option<[u8; 16]>, StorageError> {
        let identity = self.identity_key.read();
        let Some(replica) = self.read_replica_for_identity(&identity)? else {
            return Ok(None);
        };
        Ok(Some(self.replica_fresh(&identity, replica)?.id))
    }

    /// docs/spec/storage/durability.md, Marker: the first send of a stretch sets the marker, in a
    /// commit its caller fences before the send; whether it set it.
    pub(super) fn replica_arm(&self) -> Result<bool, StorageError> {
        self.replica_id()?;
        let identity = self.identity_key.read();
        let mut replica = self.ensure_replica_for_identity(&identity, false)?;
        if replica.marker {
            return Ok(false);
        }
        replica.marker = true;
        self.write_replica_for_identity(&identity, &replica)?;
        Ok(true)
    }

    /// docs/spec/storage/durability.md, Marker: an edge's fence or a close clears the marker in the
    /// commit it syncs; whether it was set.
    pub(super) fn replica_disarm(&self) -> Result<bool, StorageError> {
        let identity = self.identity_key.read();
        let Some(mut replica) = self.read_replica_for_identity(&identity)? else {
            return Ok(false);
        };
        if !replica.marker {
            return Ok(false);
        }
        replica.marker = false;
        self.write_replica_for_identity(&identity, &replica)?;
        Ok(true)
    }

    /// The replica as it stands: its writer and the retired ones, oldest first.
    pub(super) fn replica_record(&self) -> Result<ReplicaRecord, StorageError> {
        self.replica_id()?;
        self.ensure_replica_for_identity(&self.identity_key.read(), false)
    }

    /// docs/spec/sync/reclaim.yaml, Fresh, Sealed: the replica `writer` derives from, the current
    /// one or a retired one the replica still names; none for any other writer.
    pub(super) fn replica_named(&self, writer: &Writer) -> Result<Option<[u8; 16]>, StorageError> {
        let Some(replica) = self.read_replica_for_identity(&self.identity_key.read())? else {
            return Ok(None);
        };
        Ok(std::iter::once(replica.id)
            .chain(replica.retired.iter().map(|retired| retired.id))
            .find(|id| Writer::replica(&Hex::encode(id)) == *writer))
    }

    /// docs/spec/sync/reclaim.yaml, Fresh, Sealed: the store's own writers, the current one and
    /// each retired one, at an open or a rotation, the replica still names.
    #[cfg(feature = "counters")]
    pub(crate) fn replica_writers_count(&self) -> u64 {
        self.store()
            .writers
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    pub(super) fn replica_writers(&self) -> Result<Vec<Writer>, StorageError> {
        #[cfg(feature = "counters")]
        self.store()
            .writers
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let Some(replica) = self.read_replica_for_identity(&self.identity_key.read())? else {
            return Ok(Vec::new());
        };
        Ok(std::iter::once(replica.id)
            .chain(replica.retired.iter().map(|retired| retired.id))
            .map(|id| Writer::replica(&Hex::encode(&id)))
            .collect())
    }

    /// docs/spec/sync/reclaim.yaml, Sealed: each retired writer `sealed` names is sealed, a call
    /// naming it answered, and named no more; a cut that takes this commit back keeps it unsealed,
    /// and the next call names it again, which changes nothing.
    pub(super) fn replica_sealed(&self, sealed: &[[u8; 16]]) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        let Some(mut replica) = self.read_replica_for_identity(&identity)? else {
            return Ok(());
        };
        let mut changed = false;
        for retired in &mut replica.retired {
            if !retired.sealed && sealed.contains(&retired.id) {
                retired.sealed = true;
                changed = true;
            }
        }
        changed |= self.replica_left(&identity, &mut replica)?;
        if !changed {
            return Ok(());
        }
        self.write_replica_for_identity(&identity, &replica)
    }

    /// docs/spec/sync/reclaim.yaml, Sealed: a sealed writer leaves `replica` once no field holds a
    /// row or record of it: a log's row of it owed, unlanded or deferred, or a held field's
    /// pending record; whether any left. One walk of each, the rows no log has answered and the
    /// held fields' pending records, at a seal's answer and an open, and none while no writer is
    /// sealed.
    fn replica_left(
        &self,
        identity: &str,
        replica: &mut ReplicaRecord,
    ) -> Result<bool, StorageError> {
        let sealed: Vec<Writer> = replica
            .retired
            .iter()
            .filter(|retired| retired.sealed)
            .map(|retired| Writer::replica(&Hex::encode(&retired.id)))
            .collect();
        if sealed.is_empty() {
            return Ok(false);
        }
        let holding = self.driver.keys(&mut |keys| {
            let mut holding = keys.field_pending_writers(identity, &sealed)?;
            let rest: Vec<Writer> = sealed
                .iter()
                .filter(|writer| !holding.contains(writer))
                .copied()
                .collect();
            if !rest.is_empty() {
                holding.extend(keys.held_writers(identity, &rest)?);
            }
            Ok(holding)
        })?;
        let before = replica.retired.len();
        replica.retired.retain(|retired| {
            !retired.sealed || holding.contains(&Writer::replica(&Hex::encode(&retired.id)))
        });
        Ok(replica.retired.len() != before)
    }

    /// A fresh id for this identity's replica, under the root it keeps, in one transaction with
    /// the replica's records going again under the fresh id's writer (`fields_rotate`) and its held
    /// fields taking that writer over (`held_retake`); the id it leaves retires sealed, named while
    /// a field holds a row of it (docs/spec/sync/reclaim.yaml, Sealed).
    pub(super) fn replica_rotate(&self) -> Result<super::views::replica::Rotated, StorageError> {
        let id = self.store().entropy.lock().uuid();
        let identity_key = self.identity_key.read();
        let released = self.atomic(|| {
            let replica = match self.read_replica_for_identity(&identity_key)? {
                Some(mut left) => {
                    let fields = self.fields_replica()?;
                    // Below every queued record, each of which moves to the fresh writer, so
                    // `retired_of` names it for none.
                    let through = left
                        .retired
                        .last()
                        .map_or_default(|retired| retired.through);
                    left.retired.push(Retired {
                        id: left.id,
                        through,
                        sealed: true,
                        draw: fields.draw,
                        from: fields.base - fields.drawn,
                    });
                    left.id = id;
                    left
                }
                None => ReplicaRecord::new(id, id),
            };
            self.write_replica_for_identity(&identity_key, &replica)?;
            let fresh = Writer::replica(&Hex::encode(&id));
            self.fields_rotate(fresh)?;
            #[cfg(feature = "counters")]
            if crate::UNTAKEN.swap(false, std::sync::atomic::Ordering::Relaxed) {
                return Ok((Vec::new(), super::held::Written::default()));
            }
            self.held_retake(fresh)
        })?;
        *self.store().replica_id.lock() = Some(id);
        Ok(super::views::replica::Rotated {
            id,
            released: released.0,
            written: released.1,
        })
    }

    /// docs/spec/sync/reclaim.yaml, Rotate: the held fields take the current writer over from every
    /// writer a rotation retired ([`Txn::held_retake`]), in one transaction.
    pub(super) fn replica_retake(&self) -> Result<super::held::Retaken, StorageError> {
        let own = Writer::replica(&Hex::encode(&self.replica_id()?));
        self.atomic(|| self.held_retake(own))
    }

    /// What a clear of `identity` keeps for its queue to settle under the replica it holds, none
    /// when the queue holds no push: its watermarks and envelopes, the field replica its counters
    /// run in, the held state of each field a queued record writes, and the mappings of the
    /// minted ids the queue names, without the heads the clear drops with their rows.
    pub(super) fn replica_deferred(
        &self,
        identity: &str,
    ) -> Result<Option<Deferred>, StorageError> {
        let queued = self
            .driver
            .keys(&mut |keys| keys.remote_queued(identity, None, usize::MAX))?;
        if queued.is_empty() {
            return Ok(None);
        }
        let mut through = 0;
        let mut places = BTreeSet::new();
        let mut rows = BTreeSet::new();
        for (_, id) in &queued {
            let push = self.queued_push_held(id)?.ok_or_else(missing_envelope)?;
            through = through.max(push.counter);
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
            for table in [Table::RemoteEnvelopes, Table::FieldReplica] {
                entries.extend(keys.entries_under(&keys.scoped(table, identity)?)?);
            }
            for kind in [
                OriginKind::PushEnvelope,
                OriginKind::QueuedBase,
                OriginKind::QueuedRuntimes,
                OriginKind::PushAuthor,
                OriginKind::PushReads,
                OriginKind::PushFrames,
                OriginKind::PushWritten,
                OriginKind::PushSwaps,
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
            queued: queued.len(),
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
        let replica = self.ensure_replica_for_identity(&self.identity_key.read(), true)?;
        *self.store().replica_id.lock() = Some(replica.id);
        Ok(replica.id)
    }

    pub(super) fn replica_root(&self) -> Result<[u8; 16], StorageError> {
        Ok(self
            .ensure_replica_for_identity(&self.identity_key.read(), false)?
            .root)
    }
}
