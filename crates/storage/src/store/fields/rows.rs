//! docs/spec/fields/disclosure.yaml

use crate::error::StorageError;
use crate::store::Txn;

impl Txn<'_> {
    /// docs/spec/fields/log.yaml, Collected;
    /// docs/spec/mutations/revisions.yaml, Named
    pub(in crate::store) fn fields_rows_deleted(
        &self,
        projections: &[crate::types::AuthoritativeRow],
    ) -> Result<(), StorageError> {
        for projection in projections
            .iter()
            .filter(|projection| projection.row.is_none())
        {
            if let Some(local) = &projection.local_document_id
                && !self.row_has_pending_edit(&projection.table, local)?
            {
                self.fields_row_gone(&projection.table, local)?;
            }
        }
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Collected;
    /// docs/spec/mutations/revisions.yaml, Named
    pub(in crate::store) fn fields_row_settled(
        &self,
        table: &str,
        row: &str,
    ) -> Result<(), StorageError> {
        if self.row_has_pending_edit(table, row)? || !self.origin_deleted(table, row)? {
            return Ok(());
        }
        self.fields_row_gone(table, row)
    }

    /// docs/spec/fields/feeds.yaml, Reasked
    pub(in crate::store) fn fields_row_gone(
        &self,
        table: &str,
        row: &str,
    ) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        let runtime = match self.store().runtime(table) {
            Ok(runtime) => runtime,
            Err(StorageError::InvalidIdent(_)) => return Ok(()),
            Err(error) => return Err(error),
        };
        if runtime.def.merge_fields.is_empty() {
            return Ok(());
        }
        self.driver
            .keys(&mut |keys| keys.fields_forget_row(&identity, table, row))
    }

    /// docs/spec/sync/reclaim.yaml, Fresh
    pub(crate) fn fields_front(&self) -> Result<Option<u64>, StorageError> {
        let replica = self.read_replica_for_identity(&self.identity_key.read())?;
        self.fields_front_of(replica.as_ref())
    }

    /// docs/spec/sync/reclaim.yaml, Fresh
    pub(crate) fn fields_acked(
        &self,
        replica: Option<&crate::keyspace::replicas::ReplicaRecord>,
    ) -> Result<Option<u64>, StorageError> {
        let front = match self.fields_front_of(replica)? {
            Some(front) => front,
            None => self.fields_replica()?.next,
        };
        Ok(front.checked_sub(1))
    }

    /// docs/spec/sync/reclaim.yaml, Fresh
    pub(crate) fn fields_front_of(
        &self,
        replica: Option<&crate::keyspace::replicas::ReplicaRecord>,
    ) -> Result<Option<u64>, StorageError> {
        let identity = self.identity_key.read();
        let after =
            replica.and_then(|replica| replica.retired.iter().map(|retired| retired.through).max());
        self.driver
            .keys(&mut |keys| keys.remote_front(&identity, after))
    }

    pub(in crate::store) fn fields_queued(&self) -> Result<Vec<String>, StorageError> {
        let identity = self.fields_identity();
        Ok(self
            .driver
            .keys(&mut |keys| {
                keys.remote_queued(&identity, std::ops::Bound::Unbounded, usize::MAX)
            })?
            .into_iter()
            .map(|(_, id)| id)
            .collect())
    }
}
