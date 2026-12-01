use super::{
    FileMetadata, FxHashSet, Holding, HostedFile, IdMapping, IdMappingContent, Lease,
    PendingDownload, PendingUpload, RemoteFile, RemoteFileState, RemoteMember, StorageError, Txn,
};

/// The content type a sealed file is stored under (docs/spec/fields/sealed.yaml, File).
pub const SEALED: &str = "application/octet-stream";

impl Txn<'_> {
    /// Deletes a file. One whose upload is still held keeps its bytes and its upload: the
    /// mutations queued before this delete replay against the hosted file, and the delete's own
    /// replay removes it there. The upload's completion drops the bytes.
    #[inline(never)]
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

    /// Files a file the device stored, whose bytes `stage` holds, inside the caller's commit: the
    /// bytes published and held, the metadata, its minted id's mapping and its pending upload.
    /// The caller forgets the stage once the commit lands.
    pub(crate) fn file_store(
        &self,
        stage: u64,
        metadata: &FileMetadata,
    ) -> Result<(), StorageError> {
        self.file_keep(stage, metadata)?;
        self.file_upload(metadata)
    }

    /// [`Self::file_store`] but its upload, which the first call naming the file writes
    /// (docs/spec/fields/sealed.yaml, Attached).
    pub(crate) fn file_keep(
        &self,
        stage: u64,
        metadata: &FileMetadata,
    ) -> Result<(), StorageError> {
        let (sha256, _) = self.stage_publish(stage)?;
        self.file_hold_here(&metadata.storage_id, &sha256)?;
        self.file_meta_write(metadata)?;
        self.id_write(&IdMapping {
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
            lease: Lease::Free,
            receipt: None,
            created_time: metadata.created_time,
            updated_time: metadata.updated_time,
        })
    }

    /// Whether the file this device stored as `storage_id` waits for a call to name it: its bytes
    /// held under its minted id, and no upload written.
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

    /// Refiles the unnamed file `metadata` names under the envelope `stage` holds, sealed from its
    /// bytes, with its upload, in the caller's commit (docs/spec/fields/sealed.yaml, Attached).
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
            ..metadata.clone()
        };
        self.file_meta_write(&sealed)?;
        self.file_upload(&sealed)?;
        Ok(sealed)
    }

    /// The first row a held page names the deployment's file `file` in.
    pub(super) fn file_holder(&self, file: &str) -> Result<Option<RemoteMember>, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.file_holder_first(&identity, file))
    }

    pub(super) fn file_meta_write(&self, metadata: &FileMetadata) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            keys.file_write(&identity, metadata)?;
            Ok(())
        })
    }

    /// Records what the rows `holdings` name of the deployment's files under `subscription`'s
    /// page, and lets go of the files the rows `exited` named: one whose bytes the device does not
    /// hold waits as a download, one the deployment no longer holds leaves the device with its
    /// bytes, and one no held page's row names any longer leaves the device while its id stays
    /// mapped. Only the rows named are read, never the page's others. Answers the device's ids of
    /// the files that left, and whether any waits.
    pub(super) fn remote_files_write(
        &self,
        subscription: &str,
        holdings: &[Holding],
        exited: &[RemoteMember],
        files: &[RemoteFile],
        now: i64,
    ) -> Result<(Vec<String>, bool), StorageError> {
        let storage = ["_storage".to_owned()];
        let mut left = self.file_holdings_write(subscription, holdings, exited)?;
        let mut waiting = false;
        for remote in files {
            // A file this device deleted, or saw the deployment delete, never comes back: ids are
            // never reused. One this device uploaded is filed under its hosted id.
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

    /// Lets go of every file a row of `subscription`'s page names, as the page leaves. Answers
    /// the device's ids of the files that left.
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

    /// Writes the files each of `holdings` names under `subscription`, in place of those it named,
    /// and drops those each of `exited` named, then lets go of each file it no longer names that
    /// no other held page names. Answers the device's ids of the files that left.
    fn file_holdings_write(
        &self,
        subscription: &str,
        holdings: &[Holding],
        exited: &[RemoteMember],
    ) -> Result<Vec<String>, StorageError> {
        let identity = self.identity_key.read();
        let mut lost = FxHashSet::default();
        self.driver.keys(&mut |keys| {
            for holding in holdings {
                let previous = keys.file_row_holdings(&identity, subscription, &holding.member)?;
                for file in &holding.files {
                    if !previous.contains(file) {
                        keys.file_holder_write(&identity, subscription, &holding.member, file)?;
                    }
                }
                for file in previous {
                    if !holding.files.contains(&file) {
                        keys.file_holder_delete(&identity, subscription, &holding.member, &file)?;
                        lost.insert(file);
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
        self.files_let_go(&lost.iter().map(String::as_str).collect())
    }

    /// Of `lost`, the files no held page names any longer leave the device, unless an upload
    /// holds them. Answers the device's ids of those that left.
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

/// A page named a file by an id that is not the deployment's (the wire refuses one), so no
/// mapping can file it and the row would read the file `null` rather than pending.
#[cold]
#[optimize(size)]
#[inline(never)]
fn unmapped(storage_id: &str) -> StorageError {
    StorageError::Invariant(format!(
        "a page names file {storage_id}, not a deployment id"
    ))
}
