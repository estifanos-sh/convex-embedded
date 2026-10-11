use std::sync::Arc;

use crate::Error;

/// The files an engine keeps, by name.
pub trait Io: Send + Sync {
    /// Opens `name`, creating it empty when absent.
    fn open(&self, name: &str) -> Result<Arc<dyn File>, Error>;
    /// Deletes `name`; a name not there is already deleted.
    fn delete(&self, name: &str) -> Result<(), Error>;
    /// Deletes `name`, which no manifest names any more, without making the delete durable: a
    /// crash may leave the file, which the next open's collection deletes.
    fn retire(&self, name: &str) -> Result<(), Error> {
        self.delete(name)
    }
    /// Whether `name` exists.
    fn has(&self, name: &str) -> Result<bool, Error>;
    /// The name of every file there is.
    fn names(&self) -> Result<Vec<String>, Error>;
    /// How many files it can hold at once, when it holds a fixed number.
    fn capacity(&self) -> Option<usize> {
        None
    }
}

/// One open file. A write is durable only once a later `sync` returns.
pub trait File: Send + Sync {
    /// Reads into `buffer` from `at`, returning how many bytes the file held there.
    fn read(&self, at: u64, buffer: &mut [u8]) -> Result<usize, Error>;
    fn write(&self, at: u64, bytes: &[u8]) -> Result<(), Error>;
    fn sync(&self) -> Result<(), Error>;
    /// Orders every write made so far before every later one, on any file, without making them
    /// durable: a power cut keeps a prefix of the writes in the order they were ordered, and the
    /// next [`Self::sync`] makes them durable. A host with no cheaper barrier syncs.
    fn order(&self) -> Result<(), Error> {
        self.sync()
    }
    fn size(&self) -> Result<u64, Error>;
    fn truncate(&self, size: u64) -> Result<(), Error>;
}
