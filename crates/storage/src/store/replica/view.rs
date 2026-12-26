use crate::store::StorageError;
use crate::store::receivers::scoped;
use crate::types::Replica;

scoped! { Replicas }

/// docs/spec/sync/reclaim.yaml, Rotate; docs/spec/principles.yaml, `NoLoss`
pub struct Rotated {
    pub replica: Replica,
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
        self.store.read(|txn| txn.atomic(|| txn.replica_arm()))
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

    /// docs/spec/sync/reclaim.yaml, Keyed
    pub fn keyed(&self, key: [u8; 32]) -> Result<(), StorageError> {
        self.store.read(|txn| {
            if let Some(replica) = txn.atomic(|| txn.replica_keyed(key))? {
                *txn.store().replica_id.lock() = Some(replica);
            }
            Ok(())
        })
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
