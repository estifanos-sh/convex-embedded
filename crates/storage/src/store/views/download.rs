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

    /// Installs `bytes` as the file `download` names, while the download still waits as it
    /// names it; answers whether it did. Bytes the store already holds under the download's
    /// digest are installed by reference, and any other are staged a chunk per commit and
    /// published with the file's metadata and hold; bytes that are not the digest and size the
    /// download names install nothing.
    pub fn install(
        &self,
        download: &PendingDownload,
        bytes: Vec<u8>,
    ) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            let now = millis(wall_ms()?);
            let expected = crate::store::content::sha256_hex_decode(&download.file.sha256);
            if let Some(sha256) = &expected {
                if txn
                    .driver
                    .keys(&mut |keys| keys.content_read(sha256))?
                    .is_some()
                {
                    return txn.atomic(|| txn.download_install(download, None, now));
                }
            }
            let stage = txn.stage_bytes(&bytes)?;
            drop(bytes);
            let (sha256, size) = txn.stage_digest(stage)?;
            if expected != Some(sha256) || i64::try_from(size).ok() != Some(download.file.size) {
                txn.stage_discard(stage)?;
                return Ok(false);
            }
            let installed = txn.atomic(|| txn.download_install(download, Some(stage), now));
            if !matches!(installed, Ok(true)) {
                txn.stage_discard(stage)?;
            }
            installed
        })
    }
}
