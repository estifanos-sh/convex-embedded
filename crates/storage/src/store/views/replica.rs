use super::scoped;
use crate::store::StorageError;

scoped! { Replica }

/// docs/spec/sync/reclaim.yaml, Rotate; docs/spec/principles.yaml, `NoLoss`
pub struct Rotated {
    pub id: [u8; 16],
    pub released: Vec<(String, i64)>,
    /// docs/spec/fields/merge.yaml, Assigned
    pub unkeyed: Vec<(String, i64)>,
    pub written: crate::Written,
}

impl Replica<'_> {
    #[doc(hidden)]
    pub fn id(&self) -> Result<[u8; 16], StorageError> {
        self.store.lock().replica_id()
    }

    /// docs/spec/sync/reclaim.yaml, Rotate
    pub fn root(&self) -> Result<[u8; 16], StorageError> {
        self.store.lock().replica_root()
    }

    /// docs/spec/sync/reclaim.yaml, Rotate, Sealed
    pub fn rotate(&self) -> Result<Rotated, StorageError> {
        self.store.lock().replica_rotate()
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
            if let Some(id) = txn.atomic(|| txn.replica_restored())? {
                *txn.store().replica_id.lock() = Some(id);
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
    pub fn writer_of(&self, commit_seq: i64) -> Result<[u8; 16], StorageError> {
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
    pub fn retired(&self) -> Result<Vec<([u8; 16], i64)>, StorageError> {
        self.store.read(|txn| {
            Ok(txn
                .replica_record()?
                .retired
                .iter()
                .filter(|retired| !retired.sealed)
                .map(|retired| (retired.id, retired.through))
                .collect())
        })
    }

    /// docs/spec/sync/reclaim.yaml, Sealed
    pub fn sealed(&self, sealed: &[[u8; 16]]) -> Result<(), StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.replica_sealed(sealed)))
    }
}
