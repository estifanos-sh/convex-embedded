pub(crate) mod view;

use super::{
    FileMetadata, FileSeal, FileState, HostedFile, IdMap, IdMappingContent, Lease, PendingDownload,
    PendingUpload, RemoteFile, RemoteFileState, ServedFile, StorageError, Txn,
};
use std::collections::{BTreeMap, BTreeSet};

/// docs/spec/fields/sealed.yaml, File
pub const SEALED: &str = "application/octet-stream";
/// docs/spec/storage/outbox.md, Items; docs/spec/fields/sealed.yaml, Stated
pub(crate) const SEALED_URL: &str = "sealed";
/// docs/spec/storage/outbox.md, Items; docs/spec/fields/sealed.yaml, Attached
pub(crate) const UNNAMED_URL: &str = "unnamed";

/// docs/spec/storage/outbox.md, Items
pub(crate) fn restored(url: Option<&str>) -> FileState {
    FileState::Own {
        seal: if url == Some(SEALED_URL) {
            FileSeal::Sealed
        } else {
            FileSeal::Plain
        },
    }
}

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
            created_time: metadata.created_time.unwrap_or(metadata.updated_time),
            updated_time: metadata.updated_time,
        })
    }

    pub(super) fn file_upload(&self, metadata: &FileMetadata) -> Result<(), StorageError> {
        self.upload_write(&PendingUpload {
            local_storage_id: metadata.storage_id.clone(),
            sha256: metadata.sha256.clone(),
            size: metadata.size,
            content_type: metadata.content_type.clone(),
            sealed: metadata.sealed(),
            lease: Lease::Free,
            receipt: None,
            created_time: metadata.created_time.unwrap_or(metadata.updated_time),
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
                // docs/spec/fields/sealed.yaml, Attached
                && keys
                    .file_read(&identity, storage_id)?
                    .is_some_and(|file| !file.sealed()))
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
            state: FileState::Own {
                seal: FileSeal::Sealed,
            },
            ..metadata.clone()
        };
        self.file_meta_write(&sealed)?;
        self.file_upload(&sealed)?;
        Ok(sealed)
    }

    pub(super) fn file_meta_write(&self, metadata: &FileMetadata) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            keys.file_write(&identity, metadata)?;
            Ok(())
        })
    }

    /// docs/spec/files/hosted.yaml, Rows, Gone
    pub(super) fn remote_files_write(
        &self,
        part: (&str, &str),
        files: &[RemoteFile],
        now: i64,
    ) -> Result<(Vec<String>, bool), StorageError> {
        let storage = ["_storage".to_owned()];
        let mut locals = BTreeMap::new();
        let mut moved = BTreeSet::new();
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
            match &remote.file {
                RemoteFileState::Gone => {
                    if self.file_gone(&local, &remote.storage_id, now)? {
                        moved.insert(local);
                    }
                }
                RemoteFileState::Hosted(_) => {
                    locals.insert(remote.storage_id.as_str(), local);
                }
            }
        }
        let told: BTreeMap<&str, &HostedFile> = files
            .iter()
            .filter_map(|remote| match &remote.file {
                RemoteFileState::Hosted(file) => Some((remote.storage_id.as_str(), file)),
                RemoteFileState::Gone => None,
            })
            .collect();
        let mut waiting = false;
        for file in self.files_told_write(part, &told)? {
            let local = match locals.get(file.as_str()) {
                Some(local) => local.clone(),
                None => match self.local_id_for_server("_storage", &file)? {
                    Some(local) => local,
                    None => continue,
                },
            };
            if let Some(settled) = self.file_settle(&file, &local, now)? {
                waiting |= settled;
                moved.insert(local);
            }
        }
        Ok((moved.into_iter().collect(), waiting))
    }

    pub(super) fn remote_files_drop(
        &self,
        part: (&str, &str),
    ) -> Result<Vec<String>, StorageError> {
        let now = self.store().clock.lock().reading.now_ms();
        Ok(self.remote_files_write(part, &[], now)?.0)
    }

    /// docs/spec/files/hosted.yaml, Leaves
    fn files_told_write(
        &self,
        part: (&str, &str),
        told: &BTreeMap<&str, &HostedFile>,
    ) -> Result<Vec<String>, StorageError> {
        let identity = self.identity_key.read();
        let mut moved = Vec::new();
        self.driver.keys(&mut |keys| {
            let held = keys.files_told(&identity, part.0, Some(part.1))?;
            #[cfg(feature = "counters")]
            crate::COMPARED.fetch_add(
                (held.len() + told.len()) as u64,
                std::sync::atomic::Ordering::Relaxed,
            );
            let held: BTreeMap<String, HostedFile> = held.into_iter().collect();
            for (id, file) in &held {
                if told.get(id.as_str()) != Some(&file) {
                    keys.file_told_delete(&identity, part, (id, file))?;
                    moved.push(id.clone());
                }
            }
            for (id, file) in told {
                if held.get(*id) != Some(*file) {
                    keys.file_told_write(&identity, part, (id, file))?;
                    if !held.contains_key(*id) {
                        moved.push((*id).to_owned());
                    }
                }
            }
            Ok(())
        })?;
        Ok(moved)
    }

    /// docs/spec/files/hosted.yaml, Install, Leaves
    fn file_settle(
        &self,
        hosted: &str,
        local: &str,
        now: i64,
    ) -> Result<Option<bool>, StorageError> {
        if self
            .id_read("_storage", local)?
            .is_some_and(|mapping| matches!(mapping.mapping, IdMappingContent::Deleted { .. }))
        {
            return Ok(None);
        }
        let identity = self.identity_key.read();
        let (prior, told) = self.driver.keys(&mut |keys| {
            Ok((
                keys.file_read(&identity, local)?,
                keys.file_told(&identity, hosted)?,
            ))
        })?;
        let next = Self::file_told(local, prior.as_ref(), told, now);
        if next == prior {
            return Ok(None);
        }
        let held = |file: &Option<FileMetadata>| {
            file.as_ref().is_some_and(|file| {
                matches!(file.state, FileState::Held { .. } | FileState::Own { .. })
            })
        };
        let pending = |file: &Option<FileMetadata>| {
            file.as_ref()
                .is_some_and(|file| matches!(file.state, FileState::Awaited { .. }))
        };
        self.driver.keys(&mut |keys| {
            match &next {
                Some(next) => keys.file_write(&identity, next)?,
                None => keys.file_delete(&identity, local)?,
            }
            if pending(&prior) == pending(&next) {
                return Ok(());
            }
            keys.download_write(&identity, local, pending(&next))
        })?;
        drop(identity);
        if held(&prior) && !held(&next) {
            self.file_release_here(local)?;
        }
        Ok(Some(pending(&next)))
    }

    fn file_told(
        local: &str,
        prior: Option<&FileMetadata>,
        told: Option<HostedFile>,
        now: i64,
    ) -> Option<FileMetadata> {
        if let Some(own) = prior
            && let FileState::Own { seal } = &own.state
        {
            // docs/spec/fields/sealed.yaml, Served
            let seal = match (seal, told.and_then(|told| told.served)) {
                (FileSeal::Plain, _) => FileSeal::Plain,
                (_, Some(ServedFile { seal, .. })) if seal != FileSeal::Plain => seal,
                _ => FileSeal::Sealed,
            };
            return Some(FileMetadata {
                state: FileState::Own { seal },
                ..own.clone()
            });
        }
        let told = told?;
        let held = prior.is_some_and(|prior| {
            matches!(prior.state, FileState::Held { .. }) && prior.sha256 == told.sha256
        });
        Some(FileMetadata {
            storage_id: local.to_owned(),
            sha256: told.sha256,
            size: told.size,
            content_type: told.content_type,
            created_time: told.created_time,
            updated_time: prior.map_or(now, |prior| prior.updated_time),
            state: match told.served {
                None => FileState::Described,
                Some(ServedFile { seal, .. }) if held => FileState::Held { seal },
                Some(ServedFile { url, seal }) => FileState::Awaited { url, seal },
            },
        })
    }

    /// docs/spec/files/hosted.yaml, Gone; docs/spec/files/storage.yaml, Delete
    fn file_gone(&self, local: &str, convex_id: &str, now: i64) -> Result<bool, StorageError> {
        let identity = self.identity_key.read();
        let held = self.driver.keys(&mut |keys| {
            if keys.upload_read(&identity, local)?.is_some() {
                return Ok(None);
            }
            let held = keys.file_read(&identity, local)?;
            if held
                .as_ref()
                .is_some_and(|held| matches!(held.state, FileState::Awaited { .. }))
            {
                keys.download_write(&identity, local, false)?;
            }
            keys.file_delete(&identity, local)?;
            Ok(Some(held.is_some_and(|held| {
                matches!(held.state, FileState::Held { .. } | FileState::Own { .. })
            })))
        })?;
        drop(identity);
        let Some(held) = held else {
            return Ok(false);
        };
        if held {
            self.file_release_here(local)?;
        }
        let created_time = self
            .id_read("_storage", local)?
            .map_or(now, |mapping| mapping.created_time);
        self.id_write(&IdMap {
            table: "_storage".to_owned(),
            local_id: local.to_owned(),
            mapping: IdMappingContent::Deleted {
                convex_id: Some(convex_id.to_owned()),
            },
            created_time,
            updated_time: now,
        })?;
        Ok(true)
    }

    pub(super) fn download_install(
        &self,
        download: &PendingDownload,
        stage: Option<u64>,
        now: i64,
    ) -> Result<bool, StorageError> {
        let identity = self.identity_key.read();
        let local = &download.local_storage_id;
        let Some(file) = self
            .driver
            .keys(&mut |keys| keys.file_read(&identity, local))?
        else {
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
        let sha256 = match stage {
            Some(stage) => self.stage_publish(stage)?.0,
            None => value::Hex::array::<32>(&file.sha256).ok_or_else(|| {
                StorageError::Unsatisfiable("a hosted file's digest is not sha256 hex".to_owned())
            })?,
        };
        self.driver
            .keys(&mut |keys| keys.download_write(&identity, local, false))?;
        drop(identity);
        self.file_hold_here(local, &sha256)?;
        self.file_meta_write(&FileMetadata {
            state: FileState::Held { seal },
            updated_time: now,
            ..file
        })?;
        Ok(true)
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub(super) fn unmapped(storage_id: &str) -> StorageError {
    StorageError::Invariant(format!(
        "a page names file {storage_id}, not a deployment id"
    ))
}
