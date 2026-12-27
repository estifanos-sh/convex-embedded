use super::file::view::Files;
use super::{FileMetadata, FileState, PendingDownload, StorageError, Txn};

impl Files<'_> {
    pub fn downloads(
        &self,
        after: Option<&str>,
        limit: usize,
    ) -> Result<Vec<PendingDownload>, StorageError> {
        self.store
            .read(|txn| txn.own(&mut |keys, identity| keys.download_page(identity, after, limit)))
    }

    pub fn install(
        &self,
        download: &PendingDownload,
        stage: Option<u64>,
    ) -> Result<Option<String>, StorageError> {
        self.store.read(|txn| {
            let now = txn.store().clock.lock().reading.now_ms();
            let expected = value::Hex::array::<32>(&download.sha256);
            let arrived = match stage {
                Some(stage) => {
                    let (sha256, size) = txn.stage_digest(stage)?;
                    expected.filter(|expected| {
                        *expected == sha256 && i64::try_from(size).ok() == Some(download.size)
                    })
                }
                None => match expected {
                    Some(sha256) => txn
                        .driver
                        .keys(&mut |keys| keys.content_read(&sha256))?
                        .map(|_| sha256),
                    None => None,
                },
            };
            let installed = match arrived {
                Some(sha256) => txn.atomic(|| txn.download_install(download, &sha256, stage, now)),
                None => Ok(false),
            };
            if let Some(stage) = stage {
                if matches!(installed, Ok(true)) {
                    txn.stage_forget(stage);
                } else {
                    txn.stage_discard(stage);
                }
            }
            Ok(installed?.then(|| download.local_storage_id.clone()))
        })
    }
}

impl Txn<'_> {
    fn download_install(
        &self,
        download: &PendingDownload,
        sha256: &[u8; 32],
        stage: Option<u64>,
        now: i64,
    ) -> Result<bool, StorageError> {
        let local = &download.local_storage_id;
        let Some(file) = self.own(&mut |keys, identity| keys.file_read(identity, local))? else {
            return Ok(false);
        };
        let seal = match &file.state {
            FileState::Awaited { url, seal }
                if *url == download.url && file.sha256 == download.sha256 =>
            {
                seal.clone()
            }
            _ => return Ok(false),
        };
        if let Some(stage) = stage {
            self.stage_publish(stage)?;
        }
        self.file_hold_here(local, sha256)?;
        let held = FileMetadata {
            state: FileState::Held {
                seal,
                stored: false,
            },
            updated_time: now,
            ..file
        };
        self.own(&mut |keys, identity| {
            keys.download_write(identity, local, false)?;
            keys.file_write(identity, &held)
        })?;
        Ok(true)
    }
}
