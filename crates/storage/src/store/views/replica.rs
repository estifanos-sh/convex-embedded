use super::scoped;
use crate::store::StorageError;

scoped! { Replica }

/// A rotation (docs/spec/sync/reclaim.yaml, Rotate): the fresh id, each held record it released
/// to be minted again under the fresh writer's tie, by field and counter, and what its held
/// fields' take-over wrote: the rows it showed and the `rejected` revisions it kept, which the
/// caller reports (docs/spec/principles.yaml, `NoLoss`).
pub struct Rotated {
    pub id: [u8; 16],
    pub released: Vec<(String, i64)>,
    pub written: crate::Written,
}

impl Replica<'_> {
    #[doc(hidden)]
    pub fn id(&self) -> Result<[u8; 16], StorageError> {
        self.store.lock().replica_id()
    }

    /// The root this identity's replica was first minted as, which every rotation keeps: every
    /// push carries it, and the deployment binds the id prefixes the replica inserts under to it.
    pub fn root(&self) -> Result<[u8; 16], StorageError> {
        self.store.lock().replica_root()
    }

    /// Replace this identity's replica id with a fresh one, keeping its root. The deployment
    /// scopes counters and reclamation by replica, so a store restored from an older copy of
    /// itself takes a new id once a push of it is answered reclaimed, rather than reuse counters
    /// the deployment has already consumed: every record it holds unresolved goes again under the
    /// fresh id's writer, counted from 0 on the wire, and it holds no pin. A record its push
    /// answered stays the retired writer's (docs/spec/sync/reclaim.yaml, Rotate), which the
    /// replica names, sealed, while a field holds a row of it (docs/spec/sync/reclaim.yaml,
    /// Sealed). The held fields take the fresh writer over in the same transaction ([`Self::retake`]);
    /// it answers the fresh id and each held record released, by field and counter, to be minted
    /// again under the fresh writer's tie.
    pub fn rotate(&self) -> Result<Rotated, StorageError> {
        self.store.lock().replica_rotate()
    }

    /// docs/spec/sync/reclaim.yaml, Rotate: the held fields take the current writer over from each
    /// writer a rotation retired that a field still writes under, or whose records no answer
    /// reached it still holds, as a rotation takes them; a record that cannot go under it leaves
    /// its field refused, kept as a `rejected` revision. The records released to be minted again
    /// under the current writer's tie, by field and counter, and what the take-over wrote, which
    /// the caller reports as a rotation's.
    pub fn retake(&self) -> Result<(Vec<(String, i64)>, crate::Written), StorageError> {
        self.store.lock().replica_retake()
    }

    /// docs/spec/storage/durability.md, Marker: before the first send of a stretch, a push or a
    /// frame, sets and counts the store's marker and fences it with the writer and every record
    /// that send carries; a later send of the stretch finds it set and fences nothing.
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

    /// docs/spec/storage/durability.md, Marker, Edges: a lifecycle edge's fence, which clears the
    /// marker in the commit it syncs while commits still land.
    pub fn edge(&self) -> Result<(), StorageError> {
        self.store.read(|txn| {
            if txn.driver.committing() {
                txn.atomic(|| txn.replica_disarm())?;
            }
            txn.driver.wal_fence_write()
        })
    }

    /// docs/spec/sync/reclaim.yaml, Sealed: the store's commits synced before a call that names a
    /// writer sealed goes, so no cut takes back the answers that drained it.
    pub fn fence(&self) -> Result<(), StorageError> {
        self.store.read(|txn| txn.driver.wal_fence_write())
    }

    /// The writer the queued record committed at `commit_seq` goes under: a retired one's
    /// through its last queued record, the current one's after (docs/spec/sync/reclaim.yaml,
    /// Owners).
    pub fn writer_of(&self, commit_seq: i64) -> Result<[u8; 16], StorageError> {
        self.store
            .read(|txn| Ok(txn.replica_record()?.writer_of(commit_seq)))
    }

    /// docs/spec/sync/reclaim.yaml, Fresh, Sealed, Owners: the store's own writers, the current one
    /// and each retired one, at an open or a rotation, the replica names while a field holds a row
    /// of it.
    #[expect(
        clippy::redundant_closure_for_method_calls,
        reason = "the method's receiver lifetimes are not general enough for a path"
    )]
    pub fn writers(&self) -> Result<Vec<sequence::Writer>, StorageError> {
        self.store.read(|txn| txn.replica_writers())
    }

    /// docs/spec/sync/reclaim.yaml, Fresh, Sealed: the writers the replica retired and no answer
    /// it holds named sealed, oldest first, each with the commit sequence of its last queued
    /// record.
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

    /// docs/spec/sync/reclaim.yaml, Sealed: the retired writers a call the deployment answered
    /// named are sealed, each leaving the replica once no field holds a row of it.
    pub fn sealed(&self, sealed: &[[u8; 16]]) -> Result<(), StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.replica_sealed(sealed)))
    }
}
