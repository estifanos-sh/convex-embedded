//! Each identity's replica id: `[Replicas][identity]` → the id's bytes; and the replicas it
//! left, whose pages the deployment still holds: `[RemoteRetiredReplicas][identity][id]` → none.

use super::table::Table;
use super::Keys;
use crate::error::StorageError;

impl Keys<'_> {
    pub(crate) fn replica_read(&mut self, identity: &str) -> Result<Option<Vec<u8>>, StorageError> {
        let key = self.key(Table::Replicas, &[identity]);
        self.read(key.as_bytes())
    }

    pub(crate) fn replica_write(&mut self, identity: &str, replica_id: &[u8]) {
        let key = self.key(Table::Replicas, &[identity]).into_bytes();
        self.write(key, replica_id.to_vec());
    }

    /// Up to `limit` identities after `after` with their replica ids, in identity order.
    pub(crate) fn replicas_after(
        &mut self,
        after: &str,
        limit: usize,
    ) -> Result<Vec<(String, Vec<u8>)>, StorageError> {
        let prefix = self.table(Table::Replicas);
        let after = prefix.clone().text(after).into_bytes();
        let mut out = Vec::new();
        self.range(
            &prefix,
            Some(&after),
            lsm::Order::Asc,
            limit,
            &mut |mut fields, value| {
                out.push((fields.text()?, value.to_vec()));
                Ok(true)
            },
        )?;
        Ok(out)
    }

    pub(crate) fn retired_write(&mut self, identity: &str, replica_id: &[u8]) {
        let key = self
            .table(Table::RemoteRetiredReplicas)
            .text(identity)
            .bytes(replica_id);
        self.write(key.into_bytes(), Vec::new());
    }

    pub(crate) fn retired_delete(&mut self, identity: &str, replica_id: &[u8]) {
        let key = self
            .table(Table::RemoteRetiredReplicas)
            .text(identity)
            .bytes(replica_id);
        self.delete(key.into_bytes());
    }

    /// Up to `limit` of the replicas the identity left, in id order.
    pub(crate) fn retired(
        &mut self,
        identity: &str,
        limit: usize,
    ) -> Result<Vec<Vec<u8>>, StorageError> {
        let prefix = self.table(Table::RemoteRetiredReplicas).text(identity);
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
