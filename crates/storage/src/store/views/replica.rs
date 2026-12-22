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
        sequence::Writer::owner(&value::Hex::spelled(&self.id), self.key.as_ref())
    }

    /// docs/spec/sync/push.yaml, Sent
    #[must_use]
    pub fn name(&self) -> ReplicaName {
        let mut text = [b'.'; ReplicaName::KEYED];
        let (id, key) = text.split_at_mut(ReplicaName::BARE);
        id.copy_from_slice(value::Hex::spelled(&self.id).as_bytes());
        let len = match &self.key {
            Some(bytes) => {
                key[1..].copy_from_slice(value::Hex::spelled(bytes).as_bytes());
                ReplicaName::KEYED
            }
            None => ReplicaName::BARE,
        };
        ReplicaName { text, len }
    }
}

/// docs/spec/sync/push.yaml, Sent: `<id>` or `<id>.<key>` in lowercase hex, laid inline.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ReplicaName {
    text: [u8; Self::KEYED],
    len: usize,
}

impl ReplicaName {
    const BARE: usize = 32;
    const KEYED: usize = 32 + 1 + 64;

    #[must_use]
    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.text[..self.len]).unwrap_or_default()
    }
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
