use super::scoped;
use crate::keyspace::bootstrap::{DEPLOYMENT_KEY, EPOCH_KEY};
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

    /// The epoch of the deployment's state this store replicated (docs/spec/sync/reset.md,
    /// Epoch), or `None` before an identity read named one.
    pub fn epoch(&self) -> Result<Option<Epoch>, StorageError> {
        self.store.snapshot(|txn| {
            txn.bootstrap_read(EPOCH_KEY)?
                .map(|bytes| Epoch::decode(&bytes))
                .transpose()
        })
    }

    pub fn epoch_write(&self, epoch: &Epoch) -> Result<(), StorageError> {
        let bytes = epoch.encode();
        self.store.read(|txn| {
            txn.atomic(|| {
                if txn.bootstrap_read(EPOCH_KEY)?.as_deref() != Some(bytes.as_slice()) {
                    txn.write_bootstrap(EPOCH_KEY, &bytes)?;
                }
                Ok(())
            })
        })
    }
}

/// The epoch of the deployment's state an identity read named (docs/spec/sync/reset.md, Epoch):
/// the one before the state's first stamp, or the stamp or reset that began it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Epoch {
    Before,
    Named(String),
}

impl Epoch {
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        match self {
            Self::Before => value::Value::Null,
            Self::Named(id) => value::Value::String(id.clone()),
        }
        .encode()
    }

    fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        match value::Value::decode(bytes) {
            Ok(value::Value::Null) => Ok(Self::Before),
            Ok(value::Value::String(id)) => Ok(Self::Named(id)),
            _ => Err(corrupt_epoch()),
        }
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn corrupt_epoch() -> StorageError {
    StorageError::IncompatibleStore("the deployment's epoch is corrupt".to_owned())
}
