use super::scoped;
use crate::store::{millis, wall_ms, PendingDownload, StorageError};

scoped! { Download }

impl Download<'_> {
    /// Up to `limit` waiting downloads past the download `after`, by local storage id.
    pub fn page(
        &self,
        after: Option<&str>,
        limit: usize,
    ) -> Result<Vec<PendingDownload>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver
                .keys(&mut |keys| keys.download_page(&identity, after, limit))
        })
    }

    /// Installs `bytes` as the file `download` names, in one commit with its metadata, while the
    /// download still waits as it names it; answers whether it did. The caller has checked the
    /// bytes against the download's size and digest.
    pub fn install(
        &self,
        download: &PendingDownload,
        bytes: Vec<u8>,
    ) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            let now = millis(wall_ms()?);
            txn.atomic(|| txn.download_install(download, bytes, now))
        })
    }
}
