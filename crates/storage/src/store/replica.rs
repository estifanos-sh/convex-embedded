use std::collections::BTreeSet;

use sequence::Writer;

use super::views::replica::{Admitted, Replica};
use crate::keyspace::counts::Count;
use crate::keyspace::fields::Place;
use crate::keyspace::replicas::{Named, ReplicaRecord, Retired};
use crate::keyspace::table::{Entries, Table};
use crate::types::{IdMap, IdMappingContent, OriginKind};

use super::views::remote::missing_envelope;
use super::{StorageError, Txn};

/// docs/spec/sync/auth/partitions.yaml, Clear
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

    /// docs/spec/sync/reclaim.yaml, Fresh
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

    /// docs/spec/sync/reclaim.yaml, Fresh
    fn replica_fresh(
        &self,
        identity: &str,
        mut replica: ReplicaRecord,
    ) -> Result<ReplicaRecord, StorageError> {
        let id = self.store().entropy.lock().uuid();
        let fresh = Replica {
            id,
            key: replica.key,
        }
        .writer();
        self.driver.keys(&mut |keys| {
            let through = keys.remote_seq_high(identity)?;
            let mut fields = keys.field_replica_read(identity)?;
            replica.retired.push(Retired {
                id: replica.id,
                through,
                sealed: false,
                draw: fields.draw,
                from: fields.base - fields.drawn,
                key: replica.key,
            });
            replica.id = id;
            replica.marker = false;
            keys.replica_write(identity, &replica)?;
            fields.redraw();
            fields.writer = Some(fresh);
            fields.next = 0;
            fields.clock = 1;
            fields.reclaimed = None;
            keys.field_replica_write(identity, &fields)
        })?;
        self.store().fields.lock().clear();
        Ok(replica)
    }

    /// docs/spec/sync/reclaim.yaml, Fresh, Copies
    pub(super) fn replica_restored(&self) -> Result<Option<Replica>, StorageError> {
        let identity = self.identity_key.read();
        let Some(replica) = self.read_replica_for_identity(&identity)? else {
            return Ok(None);
        };
        Ok(Some(self.replica_fresh(&identity, replica)?.replica()))
    }

    /// docs/spec/storage/durability.md, Marker
    pub(super) fn replica_arm(&self) -> Result<Option<u32>, StorageError> {
        self.replica_id()?;
        let identity = self.identity_key.read();
        let mut replica = self.ensure_replica_for_identity(&identity, false)?;
        if replica.marker {
            return Ok(None);
        }
        replica.marker = true;
        self.write_replica_for_identity(&identity, &replica)?;
        self.driver.keys(&mut |keys| keys.sends_add()).map(Some)
    }

    /// docs/spec/storage/durability.md, Marker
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

    pub(super) fn replica_record(&self) -> Result<ReplicaRecord, StorageError> {
        self.replica_id()?;
        self.ensure_replica_for_identity(&self.identity_key.read(), false)
    }

    /// docs/spec/sync/reclaim.yaml, Fresh, Sealed
    pub(super) fn replica_named(&self, writer: &Writer) -> Result<Option<Replica>, StorageError> {
        let Some(replica) = self.read_replica_for_identity(&self.identity_key.read())? else {
            return Ok(None);
        };
        Ok(std::iter::once(replica.replica())
            .chain(replica.retired.iter().map(Retired::replica))
            .find(|each| each.writer() == *writer))
    }

    /// docs/spec/sync/reclaim.yaml, Fresh, Sealed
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
        Ok(std::iter::once(replica.replica())
            .chain(replica.retired.iter().map(Retired::replica))
            .map(|each| each.writer())
            .collect())
    }

    /// docs/spec/sync/reclaim.yaml, Sealed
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

    /// docs/spec/sync/reclaim.yaml, Sealed
    fn replica_left(
        &self,
        identity: &str,
        replica: &mut ReplicaRecord,
    ) -> Result<bool, StorageError> {
        let sealed: Vec<Writer> = replica
            .retired
            .iter()
            .filter(|retired| retired.sealed)
            .map(|retired| retired.replica().writer())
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
        replica
            .retired
            .retain(|retired| !retired.sealed || holding.contains(&retired.replica().writer()));
        Ok(replica.retired.len() != before)
    }

    /// docs/spec/sync/reclaim.yaml, Sealed
    pub(super) fn replica_rotate(
        &self,
        key: Option<[u8; 32]>,
    ) -> Result<super::views::replica::Rotated, StorageError> {
        let id = self.store().entropy.lock().uuid();
        let identity_key = self.identity_key.read();
        let released = self.atomic(|| {
            let replica = match self.read_replica_for_identity(&identity_key)? {
                Some(mut left) => {
                    let fields = self.fields_replica()?;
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
                        key: left.key,
                    });
                    left.id = id;
                    left.key = key;
                    left
                }
                None => ReplicaRecord {
                    key,
                    ..ReplicaRecord::new(id, id)
                },
            };
            self.write_replica_for_identity(&identity_key, &replica)?;
            let fresh = replica.replica().writer();
            self.fields_rotate(fresh)?;
            // docs/spec/storage/outbox.md, Claim
            for queued in self.fields_queued()? {
                if let Some(push) = self.queued_push_held(&queued)? {
                    let claim = crate::outbox::Claim {
                        root: replica.root,
                        writer: id,
                        counter: push.counter,
                        clock: push.clock,
                        minted: push.minted,
                    };
                    self.outbox_reclaimed(&queued, claim)?;
                }
            }
            #[cfg(feature = "counters")]
            if crate::UNTAKEN.swap(false, std::sync::atomic::Ordering::Relaxed) {
                return Ok(super::held::Retaken::default());
            }
            self.held_retake(fresh)
        })?;
        let replica = Replica { id, key };
        *self.store().replica_id.lock() = Some(replica);
        Ok(super::views::replica::Rotated {
            replica,
            released: released.released,
            unkeyed: released.unkeyed,
            written: released.written,
        })
    }

    /// docs/spec/storage/outbox.md, Reconcile; docs/spec/sync/reclaim.yaml, Fresh
    pub(super) fn replica_claims(&self, claim: &crate::outbox::Claim) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        let mut replica = self.ensure_replica_for_identity(&identity, false)?;
        if replica.root == claim.root {
            return Ok(());
        }
        if !replica.retired.is_empty()
            || replica.root != replica.id
            || self.fields_replica()?.next > 0
        {
            return Err(StorageError::Invariant(
                "a replayed call claims a root other than the one its store's replica already writes under".to_owned(),
            ));
        }
        replica.root = claim.root;
        self.write_replica_for_identity(&identity, &replica)
    }

    /// docs/spec/storage/outbox.md, Reconcile; docs/spec/sync/reclaim.yaml, Fresh
    pub(super) fn replica_replayed(
        &self,
        claim: &crate::outbox::Claim,
        commit_seq: i64,
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        let mut replica = self.ensure_replica_for_identity(&identity, false)?;
        if claim.writer == replica.id {
            return Ok(());
        }
        match replica.retired.last_mut() {
            Some(last) if last.id == claim.writer => last.through = commit_seq,
            _ => {
                let fields = self.fields_replica()?;
                let key = Self::replica_held(&replica, claim.writer).map_or_else(
                    || match Self::replica_admission(&replica, claim.writer) {
                        Some(Admitted::Under(key)) => key,
                        Some(Admitted::Never) | None => None,
                    },
                    |held| held.key,
                );
                replica.retired.push(Retired {
                    id: claim.writer,
                    through: commit_seq,
                    sealed: false,
                    draw: fields.draw,
                    from: fields.base - fields.drawn,
                    key,
                });
            }
        }
        self.write_replica_for_identity(&identity, &replica)
    }

    /// docs/spec/sync/reclaim.yaml, Rotate
    pub(super) fn replica_retake(&self) -> Result<super::held::Retaken, StorageError> {
        let own = self.replica_own()?.writer();
        self.atomic(|| self.held_retake(own))
    }

    /// docs/spec/sync/auth/partitions.yaml, Clear, Unpushed
    pub(super) fn replica_deferred(
        &self,
        identity: &str,
    ) -> Result<Option<Deferred>, StorageError> {
        let queued = self.driver.keys(&mut |keys| {
            keys.remote_queued(identity, std::ops::Bound::Unbounded, usize::MAX)
        })?;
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
                OriginKind::PushSealed,
                OriginKind::PushForwarded,
                OriginKind::PushAllocated,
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
                    && (mapping.mapping == IdMappingContent::Local
                        || mapping
                            .mapping
                            .hosted()
                            .is_some_and(|hosted| hosted != mapping.local_id))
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

    /// docs/spec/sync/reclaim.yaml, Settled, Rotate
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

    /// docs/spec/fields/ids.yaml, Owner; docs/spec/storage/outbox.md, Named
    pub(super) fn replica_keyed(&self, id: [u8; 16]) -> Result<Replica, StorageError> {
        let Some(record) = self.read_replica_for_identity(&self.identity_key.read())? else {
            return Ok(Replica { id, key: None });
        };
        if let Some(held) = Self::replica_held(&record, id) {
            return Ok(held);
        }
        Ok(match Self::replica_admission(&record, id) {
            Some(Admitted::Never) => record.replica(),
            Some(Admitted::Under(key)) => Replica { id, key },
            None => Replica { id, key: None },
        })
    }

    fn replica_held(record: &ReplicaRecord, id: [u8; 16]) -> Option<Replica> {
        std::iter::once(record.replica())
            .chain(record.retired.iter().map(Retired::replica))
            .find(|each| each.id == id)
    }

    /// docs/spec/storage/outbox.md, Named
    fn replica_admission(record: &ReplicaRecord, id: [u8; 16]) -> Option<Admitted> {
        record
            .named
            .iter()
            .find(|named| named.id == id)
            .map(|named| named.admitted)
    }

    /// docs/spec/storage/outbox.md, Named
    pub(super) fn replica_unnamed(&self, ids: &[[u8; 16]]) -> Result<Vec<[u8; 16]>, StorageError> {
        let record = self.ensure_replica_for_identity(&self.identity_key.read(), false)?;
        let mut unnamed: Vec<[u8; 16]> = Vec::new();
        for &id in ids {
            if Self::replica_held(&record, id).is_none()
                && Self::replica_admission(&record, id).is_none()
                && !unnamed.contains(&id)
            {
                unnamed.push(id);
            }
        }
        Ok(unnamed)
    }

    /// docs/spec/storage/outbox.md, Named
    pub(super) fn replica_admitted(
        &self,
        admitted: &[([u8; 16], Admitted)],
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        let mut record = self.ensure_replica_for_identity(&identity, false)?;
        for &(id, admitted) in admitted {
            if Self::replica_held(&record, id).is_some()
                || Self::replica_admission(&record, id).is_some()
            {
                continue;
            }
            record.named.push(Named { id, admitted });
        }
        self.write_replica_for_identity(&identity, &record)
    }

    pub(super) fn replica_id(&self) -> Result<[u8; 16], StorageError> {
        Ok(self.replica_own()?.id)
    }

    /// docs/spec/fields/ids.yaml, Owner
    pub(super) fn replica_own(&self) -> Result<Replica, StorageError> {
        let held = *self.store().replica_id.lock();
        if let Some(replica) = held {
            return Ok(replica);
        }
        let replica = self
            .ensure_replica_for_identity(&self.identity_key.read(), true)?
            .replica();
        *self.store().replica_id.lock() = Some(replica);
        Ok(replica)
    }

    pub(super) fn replica_root(&self) -> Result<[u8; 16], StorageError> {
        Ok(self
            .ensure_replica_for_identity(&self.identity_key.read(), false)?
            .root)
    }
}
