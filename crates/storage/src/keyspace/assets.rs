//! Stored files and pending uploads, each `[table][identity][storage id]` → its metadata.

use super::record::{Record, Values};
use super::table::Table;
use super::Keys;
use crate::error::StorageError;
use crate::types::{FileMetadata, PendingUpload, UploadLease};

fn file_encode(file: &FileMetadata) -> Vec<u8> {
    Record::default()
        .text(&file.sha256)
        .int(file.size)
        .opt_text(file.content_type.as_deref())
        .opt_text(file.source.as_deref())
        .int(file.created_time)
        .int(file.updated_time)
        .into_bytes()
}

fn file_decode(storage_id: String, bytes: &[u8]) -> Result<FileMetadata, StorageError> {
    let mut values = Values::new(bytes);
    Ok(FileMetadata {
        storage_id,
        sha256: values.text()?,
        size: values.int()?,
        content_type: values.opt_text()?,
        source: values.opt_text()?,
        created_time: values.int()?,
        updated_time: values.int()?,
    })
}

fn upload_encode(upload: &PendingUpload) -> Vec<u8> {
    Record::default()
        .text(&upload.sha256)
        .int(upload.size)
        .opt_text(upload.content_type.as_deref())
        .text(upload.lease.as_str())
        .opt_text(upload.lease.owner())
        .opt_int(upload.lease.lease_until())
        .int(upload.created_time)
        .int(upload.updated_time)
        .into_bytes()
}

fn upload_decode(local_storage_id: String, bytes: &[u8]) -> Result<PendingUpload, StorageError> {
    let mut values = Values::new(bytes);
    let sha256 = values.text()?;
    let size = values.int()?;
    let content_type = values.opt_text()?;
    let state = values.text()?;
    let owner = values.opt_text()?;
    let lease_until = values.opt_int()?;
    let lease = UploadLease::decode(&state, owner, lease_until).ok_or(StorageError::Decode {
        expected: "upload state",
        index: 0,
        got: state,
    })?;
    Ok(PendingUpload {
        local_storage_id,
        sha256,
        size,
        content_type,
        lease,
        created_time: values.int()?,
        updated_time: values.int()?,
    })
}

impl Keys<'_> {
    fn file_key(&self, identity: &str, storage_id: &str) -> Vec<u8> {
        self.table(Table::Files)
            .text(identity)
            .text(storage_id)
            .into_bytes()
    }

    fn upload_key(&self, identity: &str, storage_id: &str) -> Vec<u8> {
        self.table(Table::Uploads)
            .text(identity)
            .text(storage_id)
            .into_bytes()
    }

    pub(crate) fn file_read(
        &mut self,
        identity: &str,
        storage_id: &str,
    ) -> Result<Option<FileMetadata>, StorageError> {
        self.read(&self.file_key(identity, storage_id))?
            .map(|bytes| file_decode(storage_id.to_owned(), &bytes))
            .transpose()
    }

    pub(crate) fn file_write(&mut self, identity: &str, file: &FileMetadata) {
        let key = self.file_key(identity, &file.storage_id);
        self.write(key, file_encode(file));
    }

    pub(crate) fn file_delete(&mut self, identity: &str, storage_id: &str) {
        let key = self.file_key(identity, storage_id);
        self.delete(key);
    }

    pub(crate) fn upload_read(
        &mut self,
        identity: &str,
        storage_id: &str,
    ) -> Result<Option<PendingUpload>, StorageError> {
        self.read(&self.upload_key(identity, storage_id))?
            .map(|bytes| upload_decode(storage_id.to_owned(), &bytes))
            .transpose()
    }

    /// Records a new upload; one already held under its id is refused.
    pub(crate) fn upload_create(
        &mut self,
        identity: &str,
        upload: &PendingUpload,
    ) -> Result<(), StorageError> {
        let key = self.upload_key(identity, &upload.local_storage_id);
        if self.read(&key)?.is_some() {
            return Err(StorageError::Unsatisfiable(
                "UNIQUE constraint failed: __embedded_uploads".to_owned(),
            ));
        }
        self.write(key, upload_encode(upload));
        Ok(())
    }

    pub(crate) fn upload_write(&mut self, identity: &str, upload: &PendingUpload) {
        let key = self.upload_key(identity, &upload.local_storage_id);
        self.write(key, upload_encode(upload));
    }

    pub(crate) fn upload_delete(&mut self, identity: &str, storage_id: &str) {
        let key = self.upload_key(identity, storage_id);
        self.delete(key);
    }

    /// Every upload of `identity`, by creation time and then id.
    pub(crate) fn upload_list(
        &mut self,
        identity: &str,
    ) -> Result<Vec<PendingUpload>, StorageError> {
        let prefix = self.table(Table::Uploads).text(identity);
        let mut uploads = Vec::new();
        self.range(
            &prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, value| {
                uploads.push(upload_decode(fields.text()?, value)?);
                Ok(true)
            },
        )?;
        uploads.sort_by(|a, b| {
            (a.created_time, &a.local_storage_id).cmp(&(b.created_time, &b.local_storage_id))
        });
        Ok(uploads)
    }

    pub(crate) fn upload_count(&mut self, identity: &str) -> Result<usize, StorageError> {
        let prefix = self.table(Table::Uploads).text(identity);
        let mut count = 0usize;
        self.range(&prefix, None, lsm::Order::Asc, usize::MAX, &mut |_, _| {
            count += 1;
            Ok(true)
        })?;
        Ok(count)
    }

    pub(crate) fn upload_has(&mut self, identity: &str) -> Result<bool, StorageError> {
        let prefix = self.table(Table::Uploads).text(identity);
        let mut held = false;
        self.range(&prefix, None, lsm::Order::Asc, 1, &mut |_, _| {
            held = true;
            Ok(false)
        })?;
        Ok(held)
    }

    /// Deletes the upload `owner` holds claimed; answers whether it did.
    pub(crate) fn upload_complete(
        &mut self,
        identity: &str,
        storage_id: &str,
        owner: &str,
    ) -> Result<bool, StorageError> {
        let claimed = self
            .upload_read(identity, storage_id)?
            .is_some_and(|upload| {
                matches!(upload.lease, UploadLease::Claimed { owner: ref held, .. } if held == owner)
            });
        if claimed {
            self.upload_delete(identity, storage_id);
        }
        Ok(claimed)
    }
}
