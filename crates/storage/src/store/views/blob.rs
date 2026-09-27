use super::scoped;
use crate::store::StorageError;

scoped! { Blob }

impl Blob<'_> {
    pub fn read(&self, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver.keys(&mut |keys| keys.blob_read(&identity, key))
        })
    }

    pub fn write(&self, key: &str, mut bytes: Vec<u8>) -> Result<(), StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver.keys(&mut |keys| {
                keys.blob_write(&identity, key, std::mem::take(&mut bytes));
                Ok(())
            })
        })
    }

    pub fn delete(&self, key: &str) -> Result<(), StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver.keys(&mut |keys| {
                keys.blob_delete(&identity, key);
                Ok(())
            })
        })
    }
}
