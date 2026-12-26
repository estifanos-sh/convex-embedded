use crate::store::receivers::scoped;
use crate::store::{PendingDownload, StorageError};

scoped! { Download }

impl Download<'_> {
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

    pub fn install(
        &self,
        download: &PendingDownload,
        stage: Option<u64>,
    ) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            let now = txn.store().clock.lock().reading.now_ms();
            let expected = value::Hex::array::<32>(&download.sha256);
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
            if expected != Some(sha256) || i64::try_from(size).ok() != Some(download.size) {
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
