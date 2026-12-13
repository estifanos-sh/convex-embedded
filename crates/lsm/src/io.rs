use std::sync::Arc;

use crate::Error;

/// docs/spec/storage/lsm.yaml, Filed
pub trait Io: Send + Sync {
    /// docs/spec/storage/lsm.yaml, Filed
    fn open(&self, name: &str) -> Result<Arc<dyn File>, Error>;
    /// docs/spec/storage/lsm.yaml, Filed
    fn delete(&self, name: &str) -> Result<(), Error>;
    /// docs/spec/storage/lsm.yaml, Filed
    fn retire(&self, name: &str) -> Result<(), Error> {
        self.delete(name)
    }
    /// docs/spec/storage/lsm.yaml, Filed
    fn has(&self, name: &str) -> Result<bool, Error>;
    /// docs/spec/storage/lsm.yaml, Filed
    fn names(&self) -> Result<Vec<String>, Error>;
    /// docs/spec/storage/lsm.yaml, Filed
    fn capacity(&self) -> Option<usize> {
        None
    }
}

/// docs/spec/storage/lsm.yaml, Filed
pub trait File: Send + Sync {
    /// docs/spec/storage/lsm.yaml, Filed
    fn read(&self, at: u64, buffer: &mut [u8]) -> Result<usize, Error>;
    fn write(&self, at: u64, bytes: &[u8]) -> Result<(), Error>;
    fn sync(&self) -> Result<(), Error>;
    /// docs/spec/storage/lsm.yaml, Filed
    fn order(&self) -> Result<(), Error> {
        self.sync()
    }
    /// docs/spec/storage/maintenance.md, Ordered
    fn start(&self, _at: u64, _len: u64) -> Result<(), Error> {
        Ok(())
    }
    fn size(&self) -> Result<u64, Error>;
    fn truncate(&self, size: u64) -> Result<(), Error>;
}
