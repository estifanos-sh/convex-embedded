use super::{FileMetadata, StorageError, Txn};

impl Txn<'_> {
    pub(super) fn file_meta_write(&self, metadata: &FileMetadata) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            keys.file_write(&identity, metadata);
            Ok(())
        })
    }
}
