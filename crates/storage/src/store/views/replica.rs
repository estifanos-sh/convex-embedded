use super::scoped;
use crate::store::StorageError;

scoped! { Replicas }

/// docs/spec/fields/ids.yaml, Owner
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Replica {
    pub id: [u8; 16],
    pub key: Option<[u8; 32]>,
}

impl Replica {
    /// docs/spec/fields/ids.yaml, Owner
    #[must_use]
    pub fn writer(&self) -> sequence::Writer {
        sequence::Writer::owner(&value::Hex::encode(&self.id), self.key.as_ref())
    }

    /// docs/spec/sync/push.yaml, Sent
    #[must_use]
    pub fn name(&self) -> String {
        let id = value::Hex::encode(&self.id);
        match &self.key {
            Some(key) => format!("{id}.{}", value::Hex::encode(key)),
            None => id,
        }
    }
}

/// docs/spec/storage/outbox.md, Named
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admitted {
    Never,
    Under(Option<[u8; 32]>),
}

/// docs/spec/sync/reclaim.yaml, Rotate; docs/spec/principles.yaml, `NoLoss`
pub struct Rotated {
    pub replica: Replica,
    pub released: Vec<(String, i64)>,
    /// docs/spec/fields/merge.yaml, Assigned
    pub unkeyed: Vec<(String, i64)>,
    pub written: crate::Written,
}

impl Replicas<'_> {
    #[doc(hidden)]
    pub fn id(&self) -> Result<[u8; 16], StorageError> {
        self.store.lock().replica_id()
    }

    /// docs/spec/fields/ids.yaml, Owner
    pub fn keyed(&self, id: [u8; 16]) -> Result<Replica, StorageError> {
        self.store.lock().replica_keyed(id)
    }

    /// docs/spec/storage/outbox.md, Named
    pub fn unnamed(&self, ids: &[[u8; 16]]) -> Result<Vec<[u8; 16]>, StorageError> {
        self.store.lock().replica_unnamed(ids)
    }

    /// docs/spec/storage/outbox.md, Named
    pub fn admitted(&self, named: &[([u8; 16], Admitted)]) -> Result<(), StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.replica_admitted(named)))
    }

    /// docs/spec/fields/ids.yaml, Owner
    pub fn own(&self) -> Result<Replica, StorageError> {
        self.store.lock().replica_own()
    }

    /// docs/spec/sync/reclaim.yaml, Rotate
    pub fn root(&self) -> Result<[u8; 16], StorageError> {
        self.store.lock().replica_root()
    }

    /// docs/spec/sync/reclaim.yaml, Rotate, Sealed
    pub fn rotate(&self, key: Option<[u8; 32]>) -> Result<Rotated, StorageError> {
        self.store.lock().replica_rotate(key)
    }

    /// docs/spec/sync/reclaim.yaml, Rotate
    pub fn retake(&self) -> Result<crate::Retaken, StorageError> {
        self.store.lock().replica_retake()
    }

    /// docs/spec/storage/durability.md, Marker
    pub fn arm(&self) -> Result<Option<u32>, StorageError> {
        self.store.read(|txn| {
            let Some(sends) = txn.atomic(|| txn.replica_arm())? else {
                return Ok(None);
            };
            txn.driver.wal_fence_write()?;
            Ok(Some(sends))
        })
    }

    /// docs/spec/storage/durability.md, Marker
    pub fn sends(&self) -> Result<u32, StorageError> {
        self.store
            .read(|txn| txn.driver.keys(&mut |keys| keys.sends()))
    }

    /// docs/spec/sync/reclaim.yaml, Fresh, Copies
    pub fn fresh(&self) -> Result<(), StorageError> {
        self.store.read(|txn| {
            if let Some(replica) = txn.atomic(|| txn.replica_restored())? {
                *txn.store().replica_id.lock() = Some(replica);
            }
            Ok(())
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

    /// docs/spec/sync/reclaim.yaml, Owners
    pub fn writer_of(&self, commit_seq: i64) -> Result<Replica, StorageError> {
        self.store
            .read(|txn| Ok(txn.replica_record()?.writer_of(commit_seq)))
    }

    /// docs/spec/sync/reclaim.yaml, Fresh, Sealed, Owners
    #[expect(
        clippy::redundant_closure_for_method_calls,
        reason = "the method's receiver lifetimes are not general enough for a path"
    )]
    pub fn writers(&self) -> Result<Vec<sequence::Writer>, StorageError> {
        self.store.read(|txn| txn.replica_writers())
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
        self.store
            .read(|txn| txn.atomic(|| txn.replica_sealed(sealed)))
    }
}
