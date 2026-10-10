use super::scoped;
use crate::store::StorageError;

scoped! { Blob }

impl Blob<'_> {
    /// The bytes of the file `storage_id` names, read whole: the binding's whole-buffer read
    /// until it reads a chunk at a time (`file().body`, `file().chunk`).
    pub fn read(&self, storage_id: &str) -> Result<Option<Vec<u8>>, StorageError> {
        self.store.read(|txn| txn.file_bytes(storage_id))
    }
}
