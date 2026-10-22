use super::{
    FileMetadata, FxHashSet, HostedFile, IdMapping, IdMappingContent, PendingDownload, RemoteFile,
    RemoteFileState, StorageError, Txn,
};

impl Txn<'_> {
    /// Deletes a file. One whose upload is still held keeps its bytes and its upload: the
    /// mutations queued before this delete replay against the hosted file, and the delete's own
    /// replay removes it there. The upload's completion drops the bytes.
    pub(super) fn file_delete(&self, storage_id: &str) -> Result<(), StorageError> {
        let now = self.store().clock.lock().reading.now_ms();
        let existing = self.id_read("_storage", storage_id)?;
        let deleted = IdMapping {
            table: "_storage".to_owned(),
            local_id: storage_id.to_owned(),
            mapping: IdMappingContent::Deleted {
                convex_id: existing
                    .as_ref()
                    .and_then(|mapping| mapping.convex_id().map(str::to_owned)),
            },
            created_time: existing
                .as_ref()
                .map_or(now, |mapping| mapping.created_time),
            updated_time: now,
        };
        let identity = self.identity_key.read();
        let uploading = self
            .driver
            .keys(&mut |keys| keys.upload_read(&identity, storage_id))?
            .is_some();
        self.driver
            .keys(&mut |keys| keys.file_delete(&identity, storage_id))?;
        drop(identity);
        if !uploading {
            self.file_release_here(storage_id)?;
        }
        self.id_write(&deleted)
    }

    pub(super) fn file_meta_write(&self, metadata: &FileMetadata) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            keys.file_write(&identity, metadata)?;
            Ok(())
        })
    }

    /// Records what the rows of `subscription`'s page name of the deployment's files: one the
    /// deployment names unchanged keeps the holding, bytes and download it has; one whose
    /// bytes the device does not hold waits as a download, one the deployment no longer holds
    /// leaves the device with its bytes, and one no held page names any longer leaves the device
    /// while its id stays mapped. Answers the device's ids of the files that left, and whether any
    /// waits.
    pub(super) fn remote_files_write(
        &self,
        subscription: &str,
        files: &[RemoteFile],
        now: i64,
    ) -> Result<(Vec<String>, bool), StorageError> {
        let storage = ["_storage".to_owned()];
        let mut left = self.file_holdings_write(subscription, files)?;
        let mut waiting = false;
        for remote in files {
            if remote.file == RemoteFileState::Unchanged {
                continue;
            }
            // A file this device deleted, or saw the deployment delete, never comes back: ids are
            // never reused. One this device uploaded is filed under its hosted id.
            let local = match self.id_hosted("_storage", &remote.storage_id)? {
                Some(mapping) if matches!(mapping.mapping, IdMappingContent::Deleted { .. }) => {
                    continue;
                }
                Some(mapping) => mapping.local_id,
                None => match self.local_for(
                    &storage,
                    &remote.storage_id,
                    super::id::Alias::Record(now),
                )? {
                    Some(local) => local,
                    None => continue,
                },
            };
            let identity = self.identity_key.read();
            let held = self
                .driver
                .keys(&mut |keys| keys.file_read(&identity, &local))?;
            match &remote.file {
                RemoteFileState::Unchanged => {}
                RemoteFileState::Gone => {
                    self.file_gone(&local, &remote.storage_id, held.is_some(), now)?;
                    if held.is_some() {
                        left.push(local);
                    }
                }
                RemoteFileState::Hosted(file)
                    if held.as_ref().is_some_and(|held| held.sha256 == file.sha256) =>
                {
                    self.driver.keys(&mut |keys| {
                        keys.download_delete(&identity, &local)?;
                        Ok(())
                    })?;
                }
                RemoteFileState::Hosted(file) => {
                    let download = PendingDownload {
                        local_storage_id: local,
                        storage_id: remote.storage_id.clone(),
                        file: file.clone(),
                    };
                    self.driver.keys(&mut |keys| {
                        keys.download_write(&identity, &download)?;
                        Ok(())
                    })?;
                    waiting = true;
                }
            }
        }
        Ok((left, waiting))
    }

    /// Writes the files `subscription` names as `files`, and drops the device's copy of each file
    /// it no longer names that no other held page names. Answers the device's ids of the files
    /// that left.
    fn file_holdings_write(
        &self,
        subscription: &str,
        files: &[RemoteFile],
    ) -> Result<Vec<String>, StorageError> {
        let identity = self.identity_key.read();
        let previous = self
            .driver
            .keys(&mut |keys| keys.file_holdings(&identity, subscription))?
            .into_iter()
            .collect::<FxHashSet<_>>();
        let current = files
            .iter()
            .map(|file| file.storage_id.as_str())
            .collect::<FxHashSet<_>>();
        let mut released = Vec::new();
        self.driver.keys(&mut |keys| {
            for file in &current {
                if !previous.contains(*file) {
                    keys.file_holder_write(&identity, subscription, file)?;
                }
            }
            for file in &previous {
                if !current.contains(file.as_str()) {
                    keys.file_holder_delete(&identity, subscription, file)?;
                    if !keys.file_held(&identity, file)? {
                        released.push(file.clone());
                    }
                }
            }
            Ok(())
        })?;
        released.sort();
        let mut left = Vec::new();
        for file in &released {
            let Some(local) = self.local_id_for_server("_storage", file)? else {
                continue;
            };
            let held = self.driver.keys(&mut |keys| {
                if keys.upload_read(&identity, &local)?.is_some() {
                    return Ok(false);
                }
                keys.download_delete(&identity, &local)?;
                let held = keys.file_read(&identity, &local)?.is_some();
                if held {
                    keys.file_delete(&identity, &local)?;
                }
                Ok(held)
            })?;
            if held {
                self.file_release_here(&local)?;
                left.push(local);
            }
        }
        Ok(left)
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
            keys.download_delete(&identity, local)?;
            if held {
                keys.file_delete(&identity, local)?;
            }
            Ok(())
        })?;
        drop(identity);
        if held {
            self.file_release_here(local)?;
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
        self.id_write(&deleted)
    }

    /// Installs a download while it still waits as `download` names it, in one commit: the bytes
    /// the stage `stage` holds, or, with no stage, the bytes the store already holds under its
    /// digest; its metadata; its hold; and the end of the download. Answers whether it did.
    pub(super) fn download_install(
        &self,
        download: &PendingDownload,
        stage: Option<u64>,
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
        let sha256 = match stage {
            Some(stage) => self.stage_publish(stage)?.0,
            None => value::Hex::array::<32>(sha256).ok_or_else(|| {
                StorageError::Unsatisfiable("a hosted file's digest is not sha256 hex".to_owned())
            })?,
        };
        self.driver.keys(&mut |keys| {
            keys.download_delete(&identity, local)?;
            Ok(())
        })?;
        drop(identity);
        self.file_hold_here(local, &sha256)?;
        self.file_meta_write(&metadata)?;
        Ok(true)
    }
}
