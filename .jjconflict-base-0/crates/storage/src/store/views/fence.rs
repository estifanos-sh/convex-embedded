use super::scoped;
use crate::store::{sql, StorageError};

scoped! { Fence }

impl Fence<'_> {
    pub fn write(&self) -> Result<String, StorageError> {
        self.store.read(|txn| {
            txn.active_contract()?;
            txn.leader_fence_read()?;
            txn.driver
                .execute("PRAGMA synchronous = FULL", Vec::new())?;
            let advanced = txn.atomic(|| {
                let next = txn.leader_fence_read()?.checked_add(1).ok_or_else(|| {
                    StorageError::IncompatibleStore(
                        "leader fence overflow; the store was preserved".to_owned(),
                    )
                })?;
                let encoded = next.to_string();
                txn.write_bootstrap(sql::bootstrap::LEADER_FENCE_KEY, encoded.as_bytes())?;
                Ok(encoded)
            });
            let restored = txn
                .driver
                .execute("PRAGMA synchronous = NORMAL", Vec::new());
            match advanced {
                Ok(value) => {
                    drop(restored);
                    Ok(value)
                }
                Err(error) => {
                    drop(restored);
                    Err(error)
                }
            }
        })
    }
}
