use super::scoped;
use crate::store::StorageError;

scoped! { Fence }

impl Fence<'_> {
    /// Writes the next leader fence and answers it: one past the stored fence, or past `floor`
    /// when that is higher, as it is for a reset store whose last term every worker still knows.
    pub fn write(&self, floor: Option<&str>) -> Result<String, StorageError> {
        let floor = floor
            .map(|floor| {
                floor.parse::<i64>().map_err(|_| {
                    StorageError::InvalidArgument(format!("leader fence floor {floor} is not one"))
                })
            })
            .transpose()?;
        self.store.read(|txn| {
            txn.active_contract()?;
            txn.leader_fence_read()?;
            txn.atomic(|| {
                let stored = txn.leader_fence_read()?;
                let next = stored
                    .max(floor.unwrap_or(stored))
                    .checked_add(1)
                    .ok_or_else(|| {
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
