use value::Value;

use crate::keyspace::bootstrap::{DEPLOYMENT_KEY, EPOCH_KEY};
use crate::store::StorageError;
use crate::store::receivers::{Identity, Stepped};

/// docs/spec/sync/reset.md, Epoch
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Epoch {
    Before,
    Named(String),
}

impl Epoch {
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        match self {
            Self::Before => Value::Null,
            Self::Named(id) => Value::String(id.clone()),
        }
        .encode()
    }

    fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        match Value::decode(bytes) {
            Ok(Value::Null) => Ok(Self::Before),
            Ok(Value::String(id)) => Ok(Self::Named(id)),
            _ => Err(corrupt("the deployment's epoch is corrupt".to_owned())),
        }
    }
}

impl Identity<'_, Stepped> {
    pub fn deployment(&self) -> Result<Option<Value>, StorageError> {
        self.store.snapshot(|txn| {
            txn.bootstrap_read(DEPLOYMENT_KEY)?
                .map(|bytes| {
                    Value::decode(&bytes).map_err(|error| {
                        corrupt(format!("the deployment's metadata is corrupt: {error}"))
                    })
                })
                .transpose()
        })
    }

    pub fn deployed(&self, metadata: &Value) -> Result<(), StorageError> {
        self.keep(DEPLOYMENT_KEY, &metadata.encode())
    }

    /// docs/spec/sync/reset.md, Epoch
    pub fn epoch(&self) -> Result<Option<Epoch>, StorageError> {
        self.store
            .snapshot(|txn| txn.bootstrap_kept(EPOCH_KEY, Epoch::decode))
    }

    pub fn epoch_write(&self, epoch: &Epoch) -> Result<(), StorageError> {
        self.keep(EPOCH_KEY, &epoch.encode())
    }

    fn keep(&self, key: &str, bytes: &[u8]) -> Result<(), StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                if txn.bootstrap_kept(key, |held| Ok(held == bytes))? != Some(true) {
                    txn.write_bootstrap(key, bytes)?;
                }
                Ok(())
            })
        })
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn corrupt(what: String) -> StorageError {
    StorageError::corrupt("a deployment record", what)
}
