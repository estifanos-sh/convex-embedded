//! Each identity's replica: `[Replicas][identity]` → its id's bytes, then its root's; and the
//! replicas it left, whose pages the deployment still holds:
//! `[RemoteRetiredReplicas][identity][id]` → none.

use super::table::Table;
use super::Keys;
use crate::error::StorageError;

/// An identity's replica: the id it pushes under now, and the root it was first minted as. A
/// rotation (a reclaim) changes the id and keeps the root, and the deployment binds the actors
/// and id prefixes a replica authors under to its identity and root, so they keep authoring
/// across a reclaim.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ReplicaRecord {
    pub(crate) id: [u8; 16],
    pub(crate) root: [u8; 16],
}

impl ReplicaRecord {
    pub(crate) fn encode(&self) -> Vec<u8> {
        [self.id, self.root].concat()
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let (Ok(id), Ok(root)) = (
            <[u8; 16]>::try_from(bytes.get(..16).unwrap_or_default()),
            <[u8; 16]>::try_from(bytes.get(16..).unwrap_or_default()),
        ) else {
            return Err(Self::refused(&format!("has invalid width {}", bytes.len())));
        };
        if id == [0; 16] || root == [0; 16] {
            return Err(Self::refused("is all zero"));
        }
        Ok(Self { id, root })
    }

    #[cold]
    #[inline(never)]
    fn refused(what: &str) -> StorageError {
        StorageError::IncompatibleStore(format!(
            "durable replica identity {what}; the store was preserved"
        ))
    }
}

impl Keys<'_> {
    pub(crate) fn replica_read(
        &mut self,
        identity: &str,
    ) -> Result<Option<ReplicaRecord>, StorageError> {
        let key = self.scoped(Table::Replicas, identity)?;
        self.read(key.as_bytes())?
            .map(|bytes| ReplicaRecord::decode(&bytes))
            .transpose()
    }

    pub(crate) fn replica_write(
        &mut self,
        identity: &str,
        replica: &ReplicaRecord,
    ) -> Result<(), StorageError> {
        let key = self.scoped(Table::Replicas, identity)?.into_bytes();
        self.write(key, replica.encode());
        Ok(())
    }

    /// The identities after `after` with their replicas, in identity order, until they reach
    /// `bytes` (at least one).
    pub(crate) fn replicas_after(
        &mut self,
        after: &str,
        bytes: usize,
    ) -> Result<Vec<(String, ReplicaRecord)>, StorageError> {
        let prefix = self.table(Table::Replicas);
        let after = self.scoped(Table::Replicas, after)?.into_bytes();
        let keys = &*self;
        let mut out = Vec::new();
        let mut held = 0usize;
        self.range(
            &prefix,
            Some(&after),
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, value| {
                let identity = keys.identity_of(&mut fields)?;
                held = held.saturating_add(identity.len() + value.len());
                out.push((identity, ReplicaRecord::decode(value)?));
                Ok(held < bytes)
            },
        )?;
        Ok(out)
    }

    pub(crate) fn retired_write(
        &mut self,
        identity: &str,
        replica_id: &[u8],
    ) -> Result<(), StorageError> {
        let key = self
            .scoped(Table::RemoteRetiredReplicas, identity)?
            .bytes(replica_id);
        self.write(key.into_bytes(), Vec::new());
        Ok(())
    }

    pub(crate) fn retired_delete(
        &mut self,
        identity: &str,
        replica_id: &[u8],
    ) -> Result<(), StorageError> {
        let key = self
            .scoped(Table::RemoteRetiredReplicas, identity)?
            .bytes(replica_id);
        self.delete(key.into_bytes());
        Ok(())
    }

    /// Up to `limit` of the replicas the identity left, in id order.
    pub(crate) fn retired(
        &mut self,
        identity: &str,
        limit: usize,
    ) -> Result<Vec<Vec<u8>>, StorageError> {
        let prefix = self.scoped(Table::RemoteRetiredReplicas, identity)?;
        let mut out = Vec::new();
        self.range(
            &prefix,
            None,
            lsm::Order::Asc,
            limit,
            &mut |mut fields, _| {
                out.push(fields.bytes()?);
                Ok(true)
            },
        )?;
        Ok(out)
    }
}
