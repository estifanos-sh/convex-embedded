use super::scoped;
use crate::keyspace::bootstrap::DEPLOYMENT_KEY;
use crate::store::StorageError;

scoped! { Deployment }

impl Deployment<'_> {
    /// What the deployment answered `ctx.meta.getDeploymentMetadata()` with when the store last
    /// connected to it, or `None` before it has.
    pub fn read(&self) -> Result<Option<value::Value>, StorageError> {
        self.store.snapshot(|txn| {
            txn.bootstrap_read(DEPLOYMENT_KEY)?
                .map(|bytes| {
                    value::Value::decode(&bytes).map_err(|error| {
                        StorageError::IncompatibleStore(format!(
                            "the deployment's metadata is corrupt: {error}"
                        ))
                    })
                })
                .transpose()
        })
    }

    pub fn write(&self, metadata: &value::Value) -> Result<(), StorageError> {
        let bytes = metadata.encode();
        self.store.read(|txn| {
            txn.atomic(|| {
                if txn.bootstrap_read(DEPLOYMENT_KEY)?.as_deref() != Some(bytes.as_slice()) {
                    txn.write_bootstrap(DEPLOYMENT_KEY, &bytes)?;
                }
                Ok(())
            })
        })
    }
}
