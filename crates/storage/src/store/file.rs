pub(crate) mod view;

use super::{
    FileMetadata, FileSeal, FileState, HostedFile, IdMap, IdMappingContent, Lease, PendingUpload,
    RemoteFile, ServedFile, StorageError, Txn,
};
use crate::keyspace::Keys;
use crate::outbox::{Filed, ItemRecord};
use std::collections::{BTreeMap, BTreeSet};

/// docs/spec/fields/sealed.yaml, File
pub const SEALED: &str = "application/octet-stream";
/// docs/spec/storage/outbox.md, Kept; docs/spec/fields/sealed.yaml, Stated
const SEALED_URL: &str = "sealed";
/// docs/spec/storage/outbox.md, Kept; docs/spec/fields/sealed.yaml, Attached
pub(crate) const UNNAMED_URL: &str = "unnamed";
/// docs/spec/storage/outbox.md, Kept; docs/spec/files/storage.yaml, Local
const LOCAL_URL: &str = "local";

/// docs/spec/storage/outbox.md, Kept
pub(crate) fn restored(url: Option<&str>) -> FileState {
    let seal = match url {
        Some(LOCAL_URL) => return FileState::Local,
        Some(SEALED_URL) => FileSeal::Sealed,
        _ => FileSeal::Plain,
    };
    FileState::Own { seal }
}

/// The item of the file `storage_id`, one of this device's while its mapping is local and its row
/// stands (docs/spec/storage/outbox.md, Kept).
fn filed(
    keys: &mut Keys<'_>,
    identity: &str,
    storage_id: &str,
) -> Result<Option<Vec<u8>>, StorageError> {
    let Some(metadata) = keys.file_read(identity, storage_id)? else {
        return Ok(None);
    };
    let (Some(digest), Some(created)) = (
        value::Hex::array::<32>(&metadata.sha256),
        metadata.created_time,
    ) else {
        return Ok(None);
    };
    let Some(content) = keys.content_read(&digest)? else {
        return Ok(None);
    };
    let Some(body) = keys.body_read(content.id)? else {
        return Ok(None);
    };
    let named = keys.upload_read(identity, storage_id)?.is_some();
    let mut item = ItemRecord::new(identity);
    item.file(&Filed {
        id: storage_id,
        content_type: metadata.content_type.as_deref(),
        url: match metadata.state {
            FileState::Local => Some(LOCAL_URL),
            _ if metadata.sealed() => Some(SEALED_URL),
            _ => (!named).then_some(UNNAMED_URL),
        },
        created,
        size: body.size,
        digest,
    });
    Ok(Some(item.finish()))
}
pub(super) fn storage_map(
    local_id: &str,
    mapping: IdMappingContent,
    created_time: i64,
    updated_time: i64,
) -> IdMap {
    IdMap {
        table: "_storage".to_owned(),
        local_id: local_id.to_owned(),
        mapping,
        created_time,
        updated_time,
    }
}

pub(super) fn deleted(mapping: Option<&IdMap>) -> bool {
    mapping.is_some_and(|mapping| matches!(mapping.mapping, IdMappingContent::Deleted { .. }))
}

fn file_size(size: u64) -> Result<i64, StorageError> {
    i64::try_from(size)
        .map_err(|_| StorageError::InvalidArgument("the file is too large to size".to_owned()))
}

impl Txn<'_> {
    /// Writes or deletes the item of the file `storage_id` as it now stands
    /// (docs/spec/storage/outbox.md, Kept).
    #[inline(never)]
    pub(super) fn file_item(&self, storage_id: &str) -> Result<(), StorageError> {
        let local = self
            .id_read("_storage", storage_id)?
            .is_some_and(|mapping| matches!(mapping.mapping, IdMappingContent::Local));
        self.own(&mut |keys, identity| {
            let item = if local {
                filed(keys, identity, storage_id)?
            } else {
                None
            };
            let Some(item) = item else {
                keys.chunks_delete(identity, storage_id)?;
                return keys.item_delete(identity, ("", storage_id));
            };
            keys.item_write(identity, ("", storage_id), item)
        })
    }

    pub(super) fn own<T>(
        &self,
        work: &mut dyn FnMut(&mut Keys<'_>, &str) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| work(keys, &identity))
    }

    #[inline(never)]
    pub(super) fn file_delete(&self, storage_id: &str) -> Result<(), StorageError> {
        {
            let mut changed = self.changed.borrow_mut();
            changed.file(storage_id);
            changed.upload();
        }
        let now = self.store().clock.lock().reading.now_ms();
        let existing = self.id_read("_storage", storage_id)?;
        let convex_id = existing
            .as_ref()
            .and_then(|mapping| mapping.convex_id().map(str::to_owned));
        let uploading = self.own(&mut |keys, identity| {
            let uploading = keys.upload_read(identity, storage_id)?.is_some();
            keys.file_delete(identity, storage_id)?;
            Ok(uploading)
        })?;
        if !uploading {
            self.file_release_here(storage_id)?;
        }
        self.id_write(&storage_map(
            storage_id,
            IdMappingContent::Deleted { convex_id },
            existing.map_or(now, |mapping| mapping.created_time),
            now,
        ))?;
        self.file_item(storage_id)
    }

    pub(crate) fn file_store(
        &self,
        stage: u64,
        metadata: &FileMetadata,
    ) -> Result<(), StorageError> {
        self.file_keep(stage, metadata)?;
        // docs/spec/files/storage.yaml, Local
        match metadata.state {
            FileState::Local => Ok(()),
            _ => self.file_upload(metadata),
        }
    }

    /// docs/spec/fields/sealed.yaml, Attached
    pub(crate) fn file_keep(
        &self,
        stage: u64,
        metadata: &FileMetadata,
    ) -> Result<(), StorageError> {
        let (sha256, _) = self.stage_publish(stage)?;
        self.file_hold_here(&metadata.storage_id, &sha256)?;
        self.changed.borrow_mut().file(&metadata.storage_id);
        self.own(&mut |keys, identity| keys.file_write(identity, metadata))?;
        self.id_write(&storage_map(
            &metadata.storage_id,
            IdMappingContent::Local,
            metadata.created_time.unwrap_or(metadata.updated_time),
            metadata.updated_time,
        ))?;
        self.file_item(&metadata.storage_id)
    }

    fn file_upload(&self, metadata: &FileMetadata) -> Result<(), StorageError> {
        let upload = PendingUpload {
            local_storage_id: metadata.storage_id.clone(),
            sha256: metadata.sha256.clone(),
            size: metadata.size,
            content_type: metadata.content_type.clone(),
            sealed: metadata.sealed(),
            lease: Lease::Free,
            receipt: None,
            created_time: metadata.created_time.unwrap_or(metadata.updated_time),
            updated_time: metadata.updated_time,
        };
        self.changed.borrow_mut().upload();
        self.own(&mut |keys, identity| keys.upload_create(identity, &upload))?;
        self.file_item(&metadata.storage_id)
    }

    /// docs/spec/fields/sealed.yaml, Attached
    fn file_unnamed(&self, storage_id: &str) -> Result<Option<FileMetadata>, StorageError> {
        let local = self
            .id_read("_storage", storage_id)?
            .is_some_and(|mapping| matches!(mapping.mapping, IdMappingContent::Local));
        if !local {
            return Ok(None);
        }
        self.own(&mut |keys, identity| {
            if keys.upload_read(identity, storage_id)?.is_some() {
                return Ok(None);
            }
            Ok(keys.file_read(identity, storage_id)?.filter(|file| {
                matches!(
                    file.state,
                    FileState::Own {
                        seal: FileSeal::Plain
                    }
                )
            }))
        })
    }

    /// docs/spec/fields/sealed.yaml, Attached
    fn file_reseal(
        &self,
        stage: u64,
        metadata: FileMetadata,
    ) -> Result<FileMetadata, StorageError> {
        let (sha256, size) = self.stage_publish(stage)?;
        self.file_release_here(&metadata.storage_id)?;
        self.file_hold_here(&metadata.storage_id, &sha256)?;
        let sealed = FileMetadata {
            sha256: value::Hex::encode(&sha256),
            size: file_size(size)?,
            content_type: Some(SEALED.to_owned()),
            updated_time: self.store().clock.lock().reading.now_ms(),
            state: FileState::Own {
                seal: FileSeal::Sealed,
            },
            ..metadata
        };
        self.changed.borrow_mut().file(&sealed.storage_id);
        self.own(&mut |keys, identity| keys.file_write(identity, &sealed))?;
        self.file_upload(&sealed)?;
        Ok(sealed)
    }

    /// docs/spec/files/hosted.yaml, Rows
    pub(super) fn remote_files_write(
        &self,
        part: (&str, &str),
        files: &[RemoteFile],
        now: i64,
    ) -> Result<(Vec<String>, bool), StorageError> {
        let storage = ["_storage".to_owned()];
        let mut locals = BTreeMap::new();
        for remote in files {
            let local = match self.id_hosted("_storage", &remote.storage_id)? {
                Some(mapping) if deleted(Some(&mapping)) => continue,
                Some(mapping) => mapping.local_id,
                None => self
                    .local_for(&storage, &remote.storage_id, super::id::Alias::Record(now))?
                    .ok_or_else(|| unmapped(&remote.storage_id))?,
            };
            locals.insert(remote.storage_id.as_str(), local);
        }
        let told: BTreeMap<&str, &HostedFile> = files
            .iter()
            .map(|remote| (remote.storage_id.as_str(), &remote.file))
            .collect();
        let mut moved = BTreeSet::new();
        let mut waiting = false;
        for file in self.files_told_write(part, &told)? {
            let local = match locals.get(file.as_str()) {
                Some(local) => Some(local.clone()),
                None => self.local_id_for_server("_storage", &file)?,
            };
            let Some(local) = local else {
                continue;
            };
            if let Some(awaited) = self.file_settle(&file, &local, now)? {
                waiting |= awaited;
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
        self.own(&mut |keys, identity| {
            let held = keys.files_told(identity, part.0)?;
            #[cfg(feature = "counters")]
            crate::COMPARED.fetch_add(
                (held.len() + told.len()) as u64,
                std::sync::atomic::Ordering::Relaxed,
            );
            let held: BTreeMap<String, HostedFile> = held.into_iter().collect();
            let mut moved = Vec::new();
            for (id, file) in &held {
                if told.get(id.as_str()) != Some(&file) {
                    keys.file_told_delete(identity, part, (id, file))?;
                    moved.push(id.clone());
                }
            }
            for (id, file) in told {
                let before = held.get(*id);
                if before != Some(*file) {
                    keys.file_told_write(identity, part, (id, file))?;
                    moved.extend(before.is_none().then(|| (*id).to_owned()));
                }
            }
            Ok(moved)
        })
    }

    /// docs/spec/files/hosted.yaml, Install, Leaves
    fn file_settle(
        &self,
        hosted: &str,
        local: &str,
        now: i64,
    ) -> Result<Option<bool>, StorageError> {
        if deleted(self.id_read("_storage", local)?.as_ref()) {
            return Ok(None);
        }
        let settled = self.own(&mut |keys, identity| {
            let prior = keys.file_read(identity, local)?;
            let told = keys.file_told(identity, hosted)?;
            let next = told_row(local, prior.as_ref(), told, now);
            if next == prior {
                return Ok(None);
            }
            match &next {
                Some(next) => keys.file_write(identity, next)?,
                None => keys.file_delete(identity, local)?,
            }
            let awaited = next.as_ref().is_some_and(FileMetadata::awaited);
            if awaited != prior.as_ref().is_some_and(FileMetadata::awaited) {
                keys.download_write(identity, local, awaited)?;
            }
            let released = prior.as_ref().is_some_and(FileMetadata::held)
                && !next.as_ref().is_some_and(FileMetadata::held);
            Ok(Some((awaited, released)))
        })?;
        let Some((awaited, released)) = settled else {
            return Ok(None);
        };
        if released {
            self.file_release_here(local)?;
        }
        Ok(Some(awaited))
    }
}

/// docs/spec/files/hosted.yaml, Leaves
fn told_row(
    local: &str,
    prior: Option<&FileMetadata>,
    told: Option<HostedFile>,
    now: i64,
) -> Option<FileMetadata> {
    if let Some(own) = prior
        && matches!(own.state, FileState::Own { .. })
        && told.as_ref().is_none_or(|told| told.served.is_none())
    {
        return Some(own.clone());
    }
    let told = told?;
    let same = prior
        .filter(|prior| prior.sha256 == told.sha256)
        .map(|prior| &prior.state);
    let state = match (told.served, same) {
        (None, _) => FileState::Described,
        (
            Some(ServedFile { seal, .. }),
            Some(FileState::Own { .. } | FileState::Held { stored: true, .. }),
        ) => FileState::Held { seal, stored: true },
        (Some(ServedFile { seal, .. }), Some(FileState::Held { .. })) => FileState::Held {
            seal,
            stored: false,
        },
        (Some(ServedFile { url, seal }), _) => FileState::Awaited { url, seal },
    };
    Some(FileMetadata {
        storage_id: local.to_owned(),
        sha256: told.sha256,
        size: told.size,
        content_type: told.content_type,
        created_time: told.created_time,
        updated_time: prior.map_or(now, |prior| prior.updated_time),
        state,
    })
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub(super) fn unmapped(storage_id: &str) -> StorageError {
    StorageError::Invariant(format!(
        "a page names file {storage_id}, not a deployment id"
    ))
}
