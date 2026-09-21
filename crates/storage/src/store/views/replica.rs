use super::Scope;
use crate::store::{StorageError, Txn};

#[cfg(any(test, feature = "testkit"))]
use crate::store::lock;
#[cfg(any(test, feature = "testkit"))]
use crate::store::sql;
#[cfg(any(test, feature = "testkit"))]
use crate::store::text_value;
#[cfg(any(test, feature = "testkit"))]
use crate::store::Value;

#[derive(Clone, Copy)]
pub struct Replica<'a> {
    pub(super) scope: Scope<'a>,
}

impl Replica<'_> {
    #[doc(hidden)]
    pub fn id(&self) -> Result<[u8; 16], StorageError> {
        self.scope.run(Txn::ensure_replica_id)
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn read_raw(&self) -> Result<Option<Vec<u8>>, StorageError> {
        self.scope.run(Txn::read_replica)
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn write_raw(&self, bytes: &[u8]) -> Result<(), StorageError> {
        self.scope.run(|txn| {
            let identity_key = txn.identity_key.read();
            txn.atomic(|| {
                txn.driver.execute(
                    sql::replication::write_replica(),
                    vec![text_value(identity_key), Value::Blob(bytes.to_vec())],
                )
            })?;
            *lock(&txn.store().replica_id) = None;
            Ok(())
        })
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn delete_raw(&self) -> Result<(), StorageError> {
        self.scope.run(|txn| {
            let identity_key = txn.identity_key.read();
            txn.atomic(|| {
                txn.driver.execute(
                    sql::replication::clear_replicas(),
                    vec![text_value(identity_key)],
                )
            })?;
            *lock(&txn.store().replica_id) = None;
            Ok(())
        })
    }
}
