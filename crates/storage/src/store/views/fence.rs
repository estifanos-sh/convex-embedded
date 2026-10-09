use super::scoped;
use crate::store::StorageError;

scoped! { Fence }

impl Fence<'_> {
    pub fn write(&self) -> Result<String, StorageError> {
        self.store.read(|txn| {
            txn.active_contract()?;
            txn.leader_fence_read()?;
            txn.atomic(|| {
                let next = txn.leader_fence_read()?.checked_add(1).ok_or_else(|| {
                    StorageError::IncompatibleStore(
                        "leader fence overflow; the store was preserved".to_owned(),
                    )
                })?;
                txn.write_bootstrap(
                    crate::keyspace::bootstrap::LEADER_FENCE_KEY,
                    &crate::keyspace::bootstrap::number(next),
                )?;
                Ok(next.to_string())
            })
        })
    }
}
