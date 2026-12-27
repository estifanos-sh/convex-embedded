use sequence::Writer;

use crate::keyspace::replicas::{ReplicaRecord, Retired};
use crate::store::receivers::{Identity, Stepped};
use crate::store::{StorageError, Txn};
use crate::types::write::Unreleased;
use crate::types::{Claim, Replica};

/// docs/spec/sync/reclaim.yaml, Rotate; docs/spec/principles.yaml, `NoLoss`
pub struct Rotated {
    pub replica: Replica,
    /// docs/spec/fields/merge.yaml, Assigned
    pub unkeyed: Vec<(String, i64)>,
    pub written: crate::Written,
}

impl Identity<'_, Stepped> {
    #[doc(hidden)]
    pub fn replica(&self) -> Result<[u8; 16], StorageError> {
        self.store.lock().replica_id()
    }

    /// docs/spec/fields/ids.yaml, Owner
    pub fn own(&self) -> Result<Replica, StorageError> {
        self.store.lock().replica_own()
    }

    /// docs/spec/sync/reclaim.yaml, Rotate
    pub fn root(&self) -> Result<[u8; 16], StorageError> {
        let txn = self.store.lock();
        let identity = txn.identity_key.read();
        Ok(txn.ensure_replica_for_identity(&identity)?.root)
    }

    /// docs/spec/sync/reclaim.yaml, Rotate, Sealed
    pub fn rotate(&self, key: Option<[u8; 32]>) -> Result<Rotated, StorageError> {
        let txn = self.store.lock();
        let replica = Replica {
            id: txn.store().entropy.lock().uuid(),
            key,
        };
        let identity = txn.identity_key.read();
        let released = txn.atomic(|| {
            let root = txn.replica_rotated(&identity, replica)?;
            txn.fields_rotate(replica.writer())?;
            txn.replica_reclaim(root, replica)?;
            #[cfg(feature = "counters")]
            if crate::UNTAKEN.swap(false, std::sync::atomic::Ordering::Relaxed) {
                return Ok(crate::Retaken::default());
            }
            txn.held_retake(replica.writer())
        })?;
        txn.store().replica_id.write(Some(replica));
        Ok(Rotated {
            replica,
            unkeyed: released.unkeyed,
            written: released.written,
        })
    }

    /// docs/spec/sync/reclaim.yaml, Rotate
    pub fn retake(&self) -> Result<crate::Retaken, StorageError> {
        let txn = self.store.lock();
        let own = txn.replica_own()?.writer();
        txn.atomic(|| txn.held_retake(own))
    }

    /// docs/spec/storage/durability.md, Marker
    pub fn arm(&self) -> Result<Option<u32>, StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                txn.replica_id()?;
                let identity = txn.identity_key.read();
                let mut record = txn.ensure_replica_for_identity(&identity)?;
                txn.replica_amend(&identity, &mut record, &|record| record.marker = true)?
                    .then(|| txn.driver.keys(&mut |keys| keys.sends_add()))
                    .transpose()
            })
        })
    }

    /// docs/spec/storage/durability.md, Marker
    pub fn armed(&self) -> Result<bool, StorageError> {
        self.store.read(|txn| Ok(txn.replica_record()?.marker))
    }

    /// docs/spec/storage/durability.md, Marker
    pub fn sends(&self) -> Result<u32, StorageError> {
        self.store
            .read(|txn| txn.driver.keys(&mut |keys| keys.sends()))
    }

    /// docs/spec/sync/reclaim.yaml, Keyed, Sealed
    pub fn keyed(&self, key: [u8; 32]) -> Result<(), StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                let identity = txn.identity_key.read();
                let mut record = txn.ensure_replica_for_identity(&identity)?;
                if record.key == Some(key) {
                    return Ok(());
                }
                let answered = record.retired.last().map(|retired| retired.through);
                let sealed = txn.writes().unanswered(answered)?.is_none();
                txn.replica_succeed(&identity, &mut record, Some(key), sealed)
            })
        })
    }

    /// docs/spec/sync/reclaim.yaml, Fresh, Copies
    pub fn fresh(&self) -> Result<(), StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                let identity = txn.identity_key.read();
                let Some(mut record) = txn.read_replica_for_identity(&identity)? else {
                    return Ok(());
                };
                txn.replica_copied(&identity, &mut record)
            })
        })
    }

    /// docs/spec/storage/durability.md, Marker, Edges
    pub fn edge(&self) -> Result<(), StorageError> {
        self.store.read(|txn| {
            if txn.driver.committing() {
                txn.atomic(|| txn.replica_disarm())?;
            }
            txn.driver.wal_fence_write()
        })
    }

    /// docs/spec/sync/reclaim.yaml, Sealed
    pub fn fence(&self) -> Result<(), StorageError> {
        self.store.read(|txn| txn.driver.wal_fence_write())
    }

    /// docs/spec/sync/reclaim.yaml, Fresh, Sealed
    pub fn retired(&self) -> Result<Vec<(Replica, i64)>, StorageError> {
        self.store.read(|txn| {
            Ok(txn
                .replica_record()?
                .retired
                .iter()
                .filter(|retired| !retired.sealed)
                .map(|retired| (retired.replica(), retired.through))
                .collect())
        })
    }

    /// docs/spec/sync/reclaim.yaml, Sealed
    pub fn sealed(&self, sealed: &[[u8; 16]]) -> Result<(), StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                let identity = txn.identity_key.read();
                let Some(mut record) = txn.read_replica_for_identity(&identity)? else {
                    return Ok(());
                };
                txn.replica_left(&identity, &mut record, sealed)
            })
        })
    }
}

impl Txn<'_> {
    pub(super) fn read_replica_for_identity(
        &self,
        identity: &str,
    ) -> Result<Option<ReplicaRecord>, StorageError> {
        self.driver.keys(&mut |keys| keys.replica_read(identity))
    }

    pub(super) fn write_replica_for_identity(
        &self,
        identity: &str,
        record: &ReplicaRecord,
    ) -> Result<(), StorageError> {
        self.driver
            .keys(&mut |keys| keys.replica_write(identity, record))
    }

    /// docs/spec/sync/reclaim.yaml, Fresh
    pub(super) fn ensure_replica_for_identity(
        &self,
        identity: &str,
    ) -> Result<ReplicaRecord, StorageError> {
        let held = self.read_replica_for_identity(identity)?;
        let Some(record) = held else {
            let id = self.store().entropy.lock().uuid();
            let record = ReplicaRecord::new(id, id);
            self.write_replica_for_identity(identity, &record)?;
            return Ok(record);
        };
        Ok(record)
    }

    fn replica_amend(
        &self,
        identity: &str,
        record: &mut ReplicaRecord,
        change: &dyn Fn(&mut ReplicaRecord),
    ) -> Result<bool, StorageError> {
        let mut next = record.clone();
        change(&mut next);
        if next == *record {
            return Ok(false);
        }
        self.write_replica_for_identity(identity, &next)?;
        *record = next;
        Ok(true)
    }

    /// docs/spec/sync/reclaim.yaml, Fresh, Sealed
    pub(super) fn open_replica_for_identity(
        &self,
        identity: &str,
    ) -> Result<Replica, StorageError> {
        let mut record = self.ensure_replica_for_identity(identity)?;
        if record.marker {
            self.replica_copied(identity, &mut record)?;
        }
        self.replica_left(identity, &mut record, &[])?;
        self.store().replica_id.write(Some(record.replica()));
        Ok(record.replica())
    }

    /// docs/spec/sync/reclaim.yaml, Copies
    fn replica_copied(
        &self,
        identity: &str,
        record: &mut ReplicaRecord,
    ) -> Result<(), StorageError> {
        record.marker = false;
        self.replica_succeed(identity, record, record.key, false)
    }

    /// docs/spec/sync/reclaim.yaml, Fresh
    fn replica_succeed(
        &self,
        identity: &str,
        record: &mut ReplicaRecord,
        key: Option<[u8; 32]>,
        sealed: bool,
    ) -> Result<(), StorageError> {
        let next = Replica {
            id: self.store().entropy.lock().uuid(),
            key,
        };
        let through = self.commit_high(identity)?;
        self.driver.keys(&mut |keys| {
            let mut fields = keys.field_replica_read(identity)?;
            record.succeed(next, through, sealed, &fields);
            keys.replica_write(identity, record)?;
            fields.redraw();
            fields.writer = Some(next.writer());
            fields.next = 0;
            fields.clock = 1;
            fields.reclaimed = None;
            keys.field_replica_write(identity, &fields)
        })?;
        self.store().replica_id.write(Some(next));
        Ok(())
    }

    /// docs/spec/sync/reclaim.yaml, Rotate
    fn replica_rotated(&self, identity: &str, next: Replica) -> Result<[u8; 16], StorageError> {
        let mut record = ReplicaRecord {
            key: next.key,
            ..ReplicaRecord::new(next.id, next.id)
        };
        if let Some(mut left) = self.read_replica_for_identity(identity)? {
            let fields = self.fields_replica()?;
            for retired in &mut left.retired {
                retired.through = 0;
            }
            left.succeed(next, 0, true, &fields);
            record = left;
        }
        self.write_replica_for_identity(identity, &record)?;
        Ok(record.root)
    }

    /// docs/spec/storage/outbox.md, Claim
    fn replica_reclaim(&self, root: [u8; 16], next: Replica) -> Result<(), StorageError> {
        for (_, pending) in self.writes().waiting()? {
            let (Unreleased::Queued(queued) | Unreleased::Refused { record: queued, .. }) = pending
            else {
                continue;
            };
            let push = queued.push;
            let claim = Claim {
                root,
                writer: next.id,
                key: next.key,
                counter: push.counter,
                clock: push.clock,
                minted: push.minted,
                time: crate::clock::millis(push.mutation_time),
            };
            self.outbox_reclaimed(&push.mutation_id, claim)?;
        }
        Ok(())
    }

    /// docs/spec/sync/reclaim.yaml, Sealed
    fn replica_left(
        &self,
        identity: &str,
        record: &mut ReplicaRecord,
        newly: &[[u8; 16]],
    ) -> Result<(), StorageError> {
        let sealed: Vec<Writer> = record
            .retired
            .iter()
            .filter(|retired| retired.sealed || newly.contains(&retired.id))
            .map(|retired| retired.replica().writer())
            .collect();
        if sealed.is_empty() {
            return Ok(());
        }
        let holding = self
            .driver
            .keys(&mut |keys| keys.held_writers(identity, &sealed))?;
        self.replica_amend(identity, record, &|record| {
            record.retired.retain_mut(|retired| {
                retired.sealed |= newly.contains(&retired.id);
                !retired.sealed || holding.contains(&retired.replica().writer())
            });
        })?;
        Ok(())
    }

    /// docs/spec/storage/durability.md, Marker
    pub(super) fn replica_disarm(&self) -> Result<(), StorageError> {
        if self.store().replica_id.lock().is_none() || self.candidate_stands()? {
            return Ok(());
        }
        let identity = self.identity_key.read();
        let Some(mut record) = self.read_replica_for_identity(&identity)? else {
            return Ok(());
        };
        self.replica_amend(&identity, &mut record, &|record| record.marker = false)?;
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Reconcile; docs/spec/sync/reclaim.yaml, Fresh
    pub(super) fn replica_claims(&self, claim: &Claim) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        let mut record = self.ensure_replica_for_identity(&identity)?;
        if record.root != claim.root
            && (!record.retired.is_empty()
                || record.root != record.id
                || self.fields_replica()?.next > 0)
        {
            return Err(claimed_root());
        }
        self.replica_amend(&identity, &mut record, &|record| record.root = claim.root)?;
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Reconcile; docs/spec/sync/reclaim.yaml, Fresh
    pub(super) fn replica_replayed(
        &self,
        claim: &Claim,
        commit_seq: i64,
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        let mut record = self.ensure_replica_for_identity(&identity)?;
        if claim.writer == record.id {
            return Ok(());
        }
        let last = record.retired.last_mut();
        if let Some(last) = last.filter(|last| last.id == claim.writer) {
            last.through = commit_seq;
        } else {
            let writer = Replica {
                id: claim.writer,
                key: claim.key,
            };
            record.retire(writer, commit_seq, false, &self.fields_replica()?);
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
        self.open_replica_for_identity(&self.identity_key.read())
    }

    pub(super) fn replica_record(&self) -> Result<ReplicaRecord, StorageError> {
        self.replica_held(None)
    }

    /// docs/spec/sync/reclaim.yaml, Fresh
    pub(super) fn replica_held(
        &self,
        held: Option<ReplicaRecord>,
    ) -> Result<ReplicaRecord, StorageError> {
        self.replica_id()?;
        if let Some(record) = held {
            return Ok(record);
        }
        self.ensure_replica_for_identity(&self.identity_key.read())
    }

    pub(super) fn replica_writers(&self) -> Result<Vec<Writer>, StorageError> {
        #[cfg(feature = "counters")]
        self.store()
            .writers
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let held = self.read_replica_for_identity(&self.identity_key.read())?;
        let Some(record) = held else {
            return Ok(Vec::new());
        };
        Ok(std::iter::once(record.replica())
            .chain(record.retired.iter().map(Retired::replica))
            .map(|replica| replica.writer())
            .collect())
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn claimed_root() -> StorageError {
    StorageError::Invariant(
        "a replayed call claims a root other than the one its store's replica already writes under"
            .to_owned(),
    )
}
