use super::{
    FileHolder, FileMetadata, FxHashSet, HostedFile, IdMap, IdMappingContent, Lease, PageRow,
    PendingDownload, PendingUpload, RemoteFile, RemoteFileState, RemoteMember, StorageError, Txn,
};

/// docs/spec/fields/sealed.yaml, File
pub const SEALED: &str = "application/octet-stream";
/// docs/spec/storage/outbox.md, Items; docs/spec/fields/sealed.yaml, Stated
pub(crate) const SEALED_URL: &str = "sealed";

impl Txn<'_> {
    #[inline(never)]
    pub(super) fn file_delete(&self, storage_id: &str) -> Result<(), StorageError> {
        let now = self.store().clock.lock().reading.now_ms();
        let existing = self.id_read("_storage", storage_id)?;
        let deleted = IdMap {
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

    pub(crate) fn file_store(
        &self,
        stage: u64,
        metadata: &FileMetadata,
    ) -> Result<(), StorageError> {
        self.file_keep(stage, metadata)?;
        self.file_upload(metadata)
    }

    /// docs/spec/fields/sealed.yaml, Attached
    pub(crate) fn file_keep(
        &self,
        stage: u64,
        metadata: &FileMetadata,
    ) -> Result<(), StorageError> {
        let (sha256, _) = self.stage_publish(stage)?;
        self.file_hold_here(&metadata.storage_id, &sha256)?;
        self.file_meta_write(metadata)?;
        self.id_write(&IdMap {
            table: "_storage".to_owned(),
            local_id: metadata.storage_id.clone(),
            mapping: IdMappingContent::Local,
            created_time: metadata.created_time,
            updated_time: metadata.updated_time,
        })
    }

    pub(super) fn file_upload(&self, metadata: &FileMetadata) -> Result<(), StorageError> {
        self.upload_write(&PendingUpload {
            local_storage_id: metadata.storage_id.clone(),
            sha256: metadata.sha256.clone(),
            size: metadata.size,
            content_type: metadata.content_type.clone(),
            sealed: metadata.sealed,
            lease: Lease::Free,
            receipt: None,
            created_time: metadata.created_time,
            updated_time: metadata.updated_time,
        })
    }

    pub(super) fn file_unnamed(&self, storage_id: &str) -> Result<bool, StorageError> {
        let local = self
            .id_read("_storage", storage_id)?
            .is_some_and(|mapping| matches!(mapping.mapping, IdMappingContent::Local));
        if !local {
            return Ok(false);
        }
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            Ok(keys.upload_read(&identity, storage_id)?.is_none()
                && keys.file_read(&identity, storage_id)?.is_some())
        })
    }

    /// docs/spec/fields/sealed.yaml, Attached
    pub(super) fn file_reseal(
        &self,
        stage: u64,
        metadata: &FileMetadata,
    ) -> Result<FileMetadata, StorageError> {
        let (sha256, size) = self.stage_publish(stage)?;
        self.file_release_here(&metadata.storage_id)?;
        self.file_hold_here(&metadata.storage_id, &sha256)?;
        let sealed = FileMetadata {
            sha256: value::Hex::encode(&sha256),
            size: i64::try_from(size).map_err(|_| {
                StorageError::InvalidArgument("the file is too large to size".to_owned())
            })?,
            content_type: Some(SEALED.to_owned()),
            updated_time: self.store().clock.lock().reading.now_ms(),
            sealed: true,
            ..metadata.clone()
        };
        self.file_meta_write(&sealed)?;
        self.file_upload(&sealed)?;
        Ok(sealed)
    }

    pub(super) fn file_holder(
        &self,
        file: &str,
        past: Option<&FileHolder>,
    ) -> Result<Option<FileHolder>, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.file_holder_after(&identity, file, past))
    }

    pub(super) fn file_meta_write(&self, metadata: &FileMetadata) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            keys.file_write(&identity, metadata)?;
            Ok(())
        })
    }

    pub(super) fn remote_files_write(
        &self,
        subscription: &str,
        holdings: &[PageRow],
        exited: &[RemoteMember],
        files: &[RemoteFile],
        now: i64,
    ) -> Result<(Vec<String>, bool), StorageError> {
        let storage = ["_storage".to_owned()];
        let (mut moved, entered) = self.file_holdings_write(subscription, holdings, exited)?;
        let mut waiting = false;
        for remote in files {
            let local = match self.id_hosted("_storage", &remote.storage_id)? {
                Some(mapping) if matches!(mapping.mapping, IdMappingContent::Deleted { .. }) => {
                    continue;
                }
                Some(mapping) => mapping.local_id,
                None => self
                    .local_for(&storage, &remote.storage_id, super::id::Alias::Record(now))?
                    .ok_or_else(|| unmapped(&remote.storage_id))?,
            };
            let identity = self.identity_key.read();
            let held = self
                .driver
                .keys(&mut |keys| keys.file_read(&identity, &local))?;
            match &remote.file {
                RemoteFileState::Gone => {
                    self.file_gone(&local, &remote.storage_id, held.is_some(), now)?;
                    if held.is_some() {
                        moved.push(local);
                    }
                }
                RemoteFileState::Hosted(file)
                    if held.as_ref().is_some_and(|held| held.sha256 == file.sha256) =>
                {
                    // docs/spec/fields/sealed.yaml, Served
                    if held.as_ref().is_some_and(|held| held.sealed)
                        && entered.contains(remote.storage_id.as_str())
                    {
                        moved.push(local.clone());
                    }
                    let named = held
                        .filter(|held| held.url.as_deref() != Some(file.url.as_str()))
                        .map(|held| FileMetadata {
                            url: Some(file.url.clone()),
                            ..held
                        });
                    self.driver.keys(&mut |keys| {
                        keys.download_delete(&identity, &local)?;
                        if let Some(named) = &named {
                            keys.file_write(&identity, named)?;
                        }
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
        Ok((moved, waiting))
    }

    pub(super) fn remote_files_drop(
        &self,
        subscription: &str,
    ) -> Result<Vec<String>, StorageError> {
        let identity = self.identity_key.read();
        let held = self
            .driver
            .keys(&mut |keys| keys.file_holdings(&identity, subscription))?;
        let mut lost = FxHashSet::default();
        self.driver.keys(&mut |keys| {
            for (member, file) in &held {
                keys.file_holder_delete(&identity, subscription, member, file)?;
                lost.insert(file.as_str());
            }
            Ok(())
        })?;
        drop(identity);
        self.files_let_go(&lost)
    }

    fn file_holdings_write<'h>(
        &self,
        subscription: &str,
        holdings: &'h [PageRow],
        exited: &[RemoteMember],
    ) -> Result<(Vec<String>, FxHashSet<&'h str>), StorageError> {
        let identity = self.identity_key.read();
        let mut entered = FxHashSet::default();
        let mut lost = FxHashSet::default();
        self.driver.keys(&mut |keys| {
            for holding in holdings {
                let previous = keys.file_row_holdings(&identity, subscription, &holding.member)?;
                let before: FxHashSet<&str> = previous.iter().map(String::as_str).collect();
                let after: FxHashSet<&str> = holding.files.iter().map(String::as_str).collect();
                #[cfg(feature = "counters")]
                crate::COMPARED.fetch_add(
                    (previous.len() + holding.files.len()) as u64,
                    std::sync::atomic::Ordering::Relaxed,
                );
                for file in &holding.files {
                    if !before.contains(file.as_str()) {
                        keys.file_holder_write(&identity, subscription, &holding.member, file)?;
                        entered.insert(file.as_str());
                    }
                }
                for file in &previous {
                    if !after.contains(file.as_str()) {
                        keys.file_holder_delete(&identity, subscription, &holding.member, file)?;
                        lost.insert(file.clone());
                    }
                }
            }
            for member in exited {
                for file in keys.file_row_holdings(&identity, subscription, member)? {
                    keys.file_holder_delete(&identity, subscription, member, &file)?;
                    lost.insert(file);
                }
            }
            Ok(())
        })?;
        drop(identity);
        let left = self.files_let_go(&lost.iter().map(String::as_str).collect())?;
        Ok((left, entered))
    }

    /// docs/spec/files/hosted.yaml, Leaves
    fn files_let_go(&self, lost: &FxHashSet<&str>) -> Result<Vec<String>, StorageError> {
        let identity = self.identity_key.read();
        let mut released = Vec::new();
        self.driver.keys(&mut |keys| {
            for file in lost {
                if !keys.file_held(&identity, file)? {
                    released.push((*file).to_owned());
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
        let deleted = IdMap {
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
            url,
            sealed,
        } = &download.file;
        let metadata = FileMetadata {
            storage_id: local.clone(),
            sha256: sha256.clone(),
            size: *size,
            content_type: content_type.clone(),
            url: Some(url.clone()),
            created_time: *created_time,
            updated_time: now,
            sealed: *sealed,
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

#[cold]
#[optimize(size)]
#[inline(never)]
fn unmapped(storage_id: &str) -> StorageError {
    StorageError::Invariant(format!(
        "a page names file {storage_id}, not a deployment id"
    ))
}
