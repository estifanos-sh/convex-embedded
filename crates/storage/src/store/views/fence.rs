use super::Scope;
use crate::store::{contract_matches_current_layout, sql, StorageError};

#[cfg(any(test, feature = "testkit"))]
use crate::store::text_value;

#[derive(Clone, Copy)]
pub struct Fence<'a> {
    pub(super) scope: Scope<'a>,
}

impl Fence<'_> {
    pub fn write(&self) -> Result<String, StorageError> {
        self.scope.run(|txn| {
            let active = txn
                .bootstrap_contract_read(sql::bootstrap::ACTIVE_CONTRACT_KEY)?
                .ok_or_else(|| {
                    StorageError::IncompatibleStore(
                        "active contract is missing; the store was preserved".to_owned(),
                    )
                })?;
            if !contract_matches_current_layout(&active) {
                return Err(StorageError::IncompatibleStore(
                    "leader fence requires the public store contract; the store was preserved"
                        .to_owned(),
                ));
            }
            txn.leader_fence_validate_for_contract(&active)?;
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

    #[cfg(any(test, feature = "testkit"))]
    #[doc(hidden)]
    pub fn write_raw(&self, value: &[u8]) -> Result<(), StorageError> {
        self.scope
            .run(|txn| txn.atomic(|| txn.write_bootstrap(sql::bootstrap::LEADER_FENCE_KEY, value)))
    }

    #[cfg(any(test, feature = "testkit"))]
    #[doc(hidden)]
    pub fn delete(&self) -> Result<(), StorageError> {
        self.scope.run(|txn| {
            txn.atomic(|| {
                txn.driver.execute(
                    sql::bootstrap::DELETE_BOOTSTRAP,
                    vec![text_value(sql::bootstrap::LEADER_FENCE_KEY.to_owned())],
                )
            })
        })
    }
}
