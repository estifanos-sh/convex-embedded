//! docs/spec/fields/disclosure.yaml

use crate::error::StorageError;
use crate::store::Txn;

impl Txn<'_> {
    /// docs/spec/sync/reclaim.yaml, Fresh
    pub(crate) fn fields_front(&self) -> Result<Option<u64>, StorageError> {
        let replica = self.read_replica_for_identity(&self.identity_key.read())?;
        let after =
            replica.and_then(|replica| replica.retired.iter().map(|retired| retired.through).max());
        self.writes().unanswered(after)
    }

    /// docs/spec/sync/drift.yaml, Diverged
    pub(crate) fn fields_acked(&self) -> Result<Option<u64>, StorageError> {
        let front = match self.fields_front()? {
            Some(front) => front,
            None => self.fields_replica()?.next,
        };
        Ok(front.checked_sub(1))
    }
}
