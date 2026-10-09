use super::{
    FileMetadata, HostedFile, IdMapping, IdMappingContent, OriginKind, PendingDownload, RemoteFile,
    StorageError, Txn,
};

impl Txn<'_> {
    pub(super) fn file_meta_write(&self, metadata: &FileMetadata) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            keys.file_write(&identity, metadata);
            Ok(())
        })
    }

    /// Records what the rows of a page name of the deployment's files: one whose bytes the device
    /// does not hold waits as a download, and one the deployment no longer holds leaves the device
    /// with its bytes. Answers the device's ids of the files that left, and whether any waits.
    pub(super) fn remote_files_write(
        &self,
        files: &[RemoteFile],
        now: i64,
    ) -> Result<(Vec<String>, bool), StorageError> {
        let storage = ["_storage".to_owned()];
        let mut left = Vec::new();
        let mut waiting = false;
        for remote in files {
            // A file this device deleted, or saw the deployment delete, never comes back: ids are
            // never reused.
            if self
                .deleted_local_id_for_server("_storage", &remote.storage_id)?
                .is_some()
            {
                continue;
            }
            let Some(local) = self.local_for(&storage, &remote.storage_id, now)? else {
                continue;
            };
            let identity = self.identity_key.read();
            let held = self
                .driver
                .keys(&mut |keys| keys.file_read(&identity, &local))?;
            match &remote.file {
                None => {
                    self.file_gone(&local, &remote.storage_id, held.is_some(), now)?;
                    if held.is_some() {
                        left.push(local);
                    }
                }
                Some(file) if held.as_ref().is_some_and(|held| held.sha256 == file.sha256) => {
                    self.driver.keys(&mut |keys| {
                        keys.download_delete(&identity, &local);
                        Ok(())
                    })?;
                }
                Some(file) => {
                    let download = PendingDownload {
                        local_storage_id: local,
                        storage_id: remote.storage_id.clone(),
                        file: file.clone(),
                    };
                    self.driver.keys(&mut |keys| {
                        keys.download_write(&identity, &download);
                        Ok(())
                    })?;
                    waiting = true;
                }
            }
        }
        Ok((left, waiting))
    }

    /// Forgets a file the deployment no longer holds: its bytes, its metadata and any download of
    /// it leave, and its id stays mapped as deleted, so a read answers that it does not exist.
    fn file_gone(
        &self,
        local: &str,
        convex_id: &str,
        held: bool,
        now: i64,
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            keys.download_delete(&identity, local);
            if held {
                keys.file_delete(&identity, local);
                keys.blob_delete(&identity, local);
            }
            Ok(())
        })?;
        if held {
            self.origin_delete(OriginKind::Blob, local.as_bytes())?;
        }
        let created_time = self
            .id_read("_storage", local)?
            .map_or(now, |mapping| mapping.created_time);
        let deleted = IdMapping {
            table: "_storage".to_owned(),
            local_id: local.to_owned(),
            mapping: IdMappingContent::Deleted {
                convex_id: Some(convex_id.to_owned()),
            },
            created_time,
            updated_time: now,
        };
        self.id_write(&deleted)?;
        self.origin_id_mapping_write(&deleted)
    }

    /// Installs the bytes of a download while it still waits as `download` names it: the blob, its
    /// metadata and the end of the download in one commit. Answers whether it did.
    pub(super) fn download_install(
        &self,
        download: &PendingDownload,
        bytes: Vec<u8>,
        now: i64,
    ) -> Result<bool, StorageError> {
        let identity = self.identity_key.read();
        let local = &download.local_storage_id;
        let waiting = self
            .driver
            .keys(&mut |keys| keys.download_read(&identity, local))?;
        if waiting.as_ref() != Some(download) {
            return Ok(false);
        }
        let HostedFile {
            sha256,
            size,
            content_type,
            created_time,
            url: _,
        } = &download.file;
        let metadata = FileMetadata {
            storage_id: local.clone(),
            sha256: sha256.clone(),
            size: *size,
            content_type: content_type.clone(),
            source: None,
            created_time: *created_time,
            updated_time: now,
        };
        let mut bytes = Some(bytes);
        self.driver.keys(&mut |keys| {
            keys.blob_write(&identity, local, bytes.take().unwrap_or_default());
            keys.download_delete(&identity, local);
            Ok(())
        })?;
        self.file_meta_write(&metadata)?;
        Ok(true)
    }
}
