use super::scoped;
use crate::store::{PendingDownload, StorageError};

scoped! { Download }

impl Download<'_> {
    /// The download the file `storage_id` waits as: a held row names it and its bytes are not
    /// installed.
    pub fn read(&self, storage_id: &str) -> Result<Option<PendingDownload>, StorageError> {
        self.store.snapshot(|txn| {
            let identity = txn.identity_key.read();
            txn.driver
                .keys(&mut |keys| keys.download_read(&identity, storage_id))
        })
    }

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

    /// Marks the download `download` names refused while it still waits as it names it: its URL
    /// answered bytes that are not the file's (docs/spec/files/hosted.yaml, Refused). Answers
    /// whether it did.
    pub fn refuse(&self, download: &PendingDownload) -> Result<bool, StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.download_refuse(download)))
    }

    /// Ends the download `download` names, while it still waits as it names it, as a file the
    /// deployment deleted: its URL answered that it holds none (docs/spec/files/hosted.yaml,
    /// Missing). Answers whether it did.
    pub fn gone(&self, download: &PendingDownload) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            let now = txn.store().clock.lock().reading.now_ms();
            txn.atomic(|| txn.download_gone(download, now))
        })
    }

    /// Installs the file `download` names while the download still waits as it names it;
    /// answers whether it did. With `stage`, from the bytes the stage holds, which must be the
    /// digest and size the download names, else nothing installs and the stage is dropped; with
    /// none, by reference to bytes the store already holds under its digest, when it does.
    pub fn install(
        &self,
        download: &PendingDownload,
        stage: Option<u64>,
    ) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            let now = txn.store().clock.lock().reading.now_ms();
            let expected = value::Hex::array::<32>(&download.file.sha256);
            let Some(stage) = stage else {
                let Some(sha256) = &expected else {
                    return Ok(false);
                };
                if txn
                    .driver
                    .keys(&mut |keys| keys.content_read(sha256))?
                    .is_none()
                {
                    return Ok(false);
                }
                return txn.atomic(|| txn.download_install(download, None, now));
            };
            let (sha256, size) = txn.stage_digest(stage)?;
            if expected != Some(sha256) || i64::try_from(size).ok() != Some(download.file.size) {
                txn.stage_discard(stage);
                return Ok(false);
            }
            let installed = txn.atomic(|| txn.download_install(download, Some(stage), now));
            if matches!(installed, Ok(true)) {
                txn.stage_forget(stage);
            } else {
                txn.stage_discard(stage);
            }
            installed
        })
    }
}
