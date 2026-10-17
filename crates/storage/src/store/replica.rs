use sequence::Writer;
use value::Hex;

use crate::keyspace::replicas::ReplicaRecord;

use super::{StorageError, Txn};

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
        let id = replica_id_create()?;
        let replica = ReplicaRecord { id, root: id };
        self.write_replica_for_identity(identity_key, replica)?;
        Ok(replica)
    }

    /// A fresh id for this identity's replica, under the root it keeps, in one transaction with
    /// what follows from it: the replica it left is retired, so the deployment is told to release
    /// its pages and pins, and the replica's records go again under the fresh id's writer
    /// (`fields_rotate`).
    pub(super) fn replica_rotate(&self) -> Result<[u8; 16], StorageError> {
        let id = replica_id_create()?;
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

pub(crate) fn replica_id_create() -> Result<[u8; 16], StorageError> {
    for _ in 0..16 {
        let replica = *uuid::Uuid::new_v4().as_bytes();
        if replica != [0; 16] {
            return Ok(replica);
        }
    }
    Err(StorageError::Unsatisfiable(
        "durable replica identity entropy exhausted".to_owned(),
    ))
}
