//! docs/spec/storage/layout.md, Assets

use super::Keys;
use super::counts::Count;
use super::fronts::Queue;
use super::key::Key;
use super::record::{Record, Values};
use super::table::Table;
use crate::error::StorageError;
use crate::types::Walk;
use crate::types::{
    FileMetadata, FileSeal, FileState, HostedFile, Lease, PendingDownload, PendingUpload,
    ServedFile, UploadPlace, UploadReceipt,
};

fn seal_encode(record: Record, seal: &FileSeal) -> Record {
    match seal {
        FileSeal::Plain => record.int(0),
        FileSeal::Sealed => record.int(1),
        FileSeal::Under { table, row } => record.int(2).text(table).text(row),
    }
}

fn seal_decode(values: &mut Values<'_>) -> Result<FileSeal, StorageError> {
    Ok(match values.int()? {
        0 => FileSeal::Plain,
        1 => FileSeal::Sealed,
        2 => FileSeal::Under {
            table: values.text()?,
            row: values.text()?,
        },
        _ => return Err(StorageError::corrupt("a file's seal", String::new())),
    })
}

fn body_encode(
    (sha256, size): (&str, i64),
    content_type: Option<&str>,
    created_time: Option<i64>,
) -> Record {
    Record::default()
        .text(sha256)
        .int(size)
        .opt_text(content_type)
        .opt_int(created_time)
}

fn file_encode(file: &FileMetadata) -> Vec<u8> {
    let body = (file.sha256.as_str(), file.size);
    let record =
        body_encode(body, file.content_type.as_deref(), file.created_time).int(file.updated_time);
    match &file.state {
        FileState::Described => record.int(0),
        FileState::Awaited { url, seal } => seal_encode(record.int(1).text(url), seal),
        FileState::Held { seal } => seal_encode(record.int(2), seal),
        FileState::Own { seal } => seal_encode(record.int(3), seal),
    }
    .into_bytes()
}

fn file_decode(storage_id: String, bytes: &[u8]) -> Result<FileMetadata, StorageError> {
    let mut values = Values::new(bytes);
    Ok(FileMetadata {
        storage_id,
        sha256: values.text()?,
        size: values.int()?,
        content_type: values.opt_text()?,
        created_time: values.opt_int()?,
        updated_time: values.int()?,
        state: match values.int()? {
            0 => FileState::Described,
            1 => FileState::Awaited {
                url: values.text()?,
                seal: seal_decode(&mut values)?,
            },
            2 => FileState::Held {
                seal: seal_decode(&mut values)?,
            },
            3 => FileState::Own {
                seal: seal_decode(&mut values)?,
            },
            _ => return Err(StorageError::corrupt("a file's state", String::new())),
        },
    })
}

fn hosted_encode(file: &HostedFile) -> Vec<u8> {
    let body = (file.sha256.as_str(), file.size);
    let record = body_encode(body, file.content_type.as_deref(), file.created_time)
        .flag(file.served.is_some());
    match &file.served {
        None => record,
        Some(served) => seal_encode(record.text(&served.url), &served.seal),
    }
    .into_bytes()
}

fn hosted_decode(bytes: &[u8]) -> Result<HostedFile, StorageError> {
    let mut values = Values::new(bytes);
    Ok(HostedFile {
        sha256: values.text()?,
        size: values.int()?,
        content_type: values.opt_text()?,
        created_time: values.opt_int()?,
        served: if values.flag()? {
            Some(ServedFile {
                url: values.text()?,
                seal: seal_decode(&mut values)?,
            })
        } else {
            None
        },
    })
}

/// docs/spec/storage/layout.md, Assets
const DESCRIBED: i64 = 2;

const fn class(file: &HostedFile) -> i64 {
    (if file.served.is_some() { 0 } else { DESCRIBED }) + (file.created_time.is_none() as i64)
}

fn upload_encode(upload: &PendingUpload) -> Vec<u8> {
    Record::default()
        .text(&upload.sha256)
        .int(upload.size)
        .opt_text(upload.content_type.as_deref())
        .opt_bytes(upload.lease.owner().as_ref().map(<[u8; 16]>::as_slice))
        .opt_bytes(
            upload
                .receipt
                .as_ref()
                .map(UploadReceipt::encode)
                .as_deref(),
        )
        .int(upload.created_time)
        .int(upload.updated_time)
        .flag(upload.sealed)
        .into_bytes()
}

fn upload_decode(local_storage_id: String, bytes: &[u8]) -> Result<PendingUpload, StorageError> {
    let mut values = Values::new(bytes);
    let sha256 = values.text()?;
    let size = values.int()?;
    let content_type = values.opt_text()?;
    let lease = Lease::decode(values.opt_bytes()?)
        .ok_or_else(|| StorageError::corrupt("upload lease", String::new()))?;
    let receipt = values
        .opt_bytes()?
        .map(|bytes| {
            UploadReceipt::decode(bytes)
                .ok_or_else(|| StorageError::corrupt("upload receipt", String::new()))
        })
        .transpose()?;
    let created_time = values.int()?;
    let updated_time = values.int()?;
    Ok(PendingUpload {
        local_storage_id,
        sha256,
        size,
        content_type,
        sealed: values.flag()?,
        lease,
        receipt,
        created_time,
        updated_time,
    })
}

impl Keys<'_> {
    fn file_key(&self, identity: &str, storage_id: &str) -> Result<Vec<u8>, StorageError> {
        Ok(self
            .keyed(Table::Files, identity, &[storage_id])?
            .into_bytes())
    }

    fn upload_key(&self, identity: &str, storage_id: &str) -> Result<Vec<u8>, StorageError> {
        Ok(self
            .keyed(Table::Uploads, identity, &[storage_id])?
            .into_bytes())
    }

    pub(crate) fn file_read(
        &mut self,
        identity: &str,
        storage_id: &str,
    ) -> Result<Option<FileMetadata>, StorageError> {
        self.read(self.file_key(identity, storage_id)?)?
            .map(|bytes| file_decode(storage_id.to_owned(), &bytes))
            .transpose()
    }

    fn file_order_key(
        &self,
        identity: &str,
        created_time: i64,
        storage_id: &str,
    ) -> Result<Vec<u8>, StorageError> {
        Ok(self
            .scoped(Table::FilesByCreated, identity)?
            .int(created_time)
            .text(storage_id)
            .into_bytes())
    }

    pub(crate) fn file_write(
        &mut self,
        identity: &str,
        file: &FileMetadata,
    ) -> Result<(), StorageError> {
        self.file_delete(identity, &file.storage_id)?;
        if let Some(created_time) = file.created_time {
            let entry = self.file_order_key(identity, created_time, &file.storage_id)?;
            self.write(entry, Vec::new());
        }
        let key = self.file_key(identity, &file.storage_id)?;
        self.write(key, file_encode(file));
        Ok(())
    }

    pub(crate) fn file_delete(
        &mut self,
        identity: &str,
        storage_id: &str,
    ) -> Result<(), StorageError> {
        if let Some(held) = self.file_read(identity, storage_id)? {
            if let Some(created_time) = held.created_time {
                let entry = self.file_order_key(identity, created_time, storage_id)?;
                self.delete(entry);
            }
            let key = self.file_key(identity, storage_id);
            self.delete(key?);
        }
        Ok(())
    }

    pub(crate) fn file_page(
        &mut self,
        identity: &str,
        page: &Walk<'_>,
    ) -> Result<Vec<FileMetadata>, StorageError> {
        let ids = self.ordered_ids(identity, Table::FilesByCreated, Table::Files, page)?;
        let mut files = Vec::with_capacity(ids.len());
        for storage_id in ids {
            files.extend(self.file_read(identity, &storage_id)?);
        }
        Ok(files)
    }

    pub(crate) fn upload_read(
        &mut self,
        identity: &str,
        storage_id: &str,
    ) -> Result<Option<PendingUpload>, StorageError> {
        self.read(self.upload_key(identity, storage_id)?)?
            .map(|bytes| upload_decode(storage_id.to_owned(), &bytes))
            .transpose()
    }

    pub(crate) fn upload_create(
        &mut self,
        identity: &str,
        upload: &PendingUpload,
    ) -> Result<(), StorageError> {
        if self
            .upload_read(identity, &upload.local_storage_id)?
            .is_some()
        {
            return Err(StorageError::Unsatisfiable(
                "UNIQUE constraint failed: __embedded_uploads".to_owned(),
            ));
        }
        self.upload_write(identity, upload)
    }

    fn uploads_by_claim(&self, identity: &str) -> Result<Queue, StorageError> {
        Ok(self.queue(self.scoped(Table::UploadsByCreated, identity)?))
    }

    fn upload_order_key(
        &self,
        identity: &str,
        unposted: bool,
        created_time: i64,
        storage_id: &str,
    ) -> Result<Vec<u8>, StorageError> {
        Ok(self
            .scoped(Table::UploadsByCreated, identity)?
            .int(i64::from(unposted))
            .int(created_time)
            .text(storage_id)
            .into_bytes())
    }

    pub(crate) fn upload_write(
        &mut self,
        identity: &str,
        upload: &PendingUpload,
    ) -> Result<(), StorageError> {
        self.upload_delete(identity, &upload.local_storage_id)?;
        let entry = self.upload_order_key(
            identity,
            upload.receipt.is_none(),
            upload.created_time,
            &upload.local_storage_id,
        )?;
        let queue = self.uploads_by_claim(identity)?;
        self.queue_write(&queue, entry, &|record| record)?;
        let key = self.upload_key(identity, &upload.local_storage_id)?;
        self.write(key, upload_encode(upload));
        self.count_add(identity, Count::Uploads, 1)
    }

    pub(crate) fn upload_delete(
        &mut self,
        identity: &str,
        storage_id: &str,
    ) -> Result<(), StorageError> {
        if let Some(held) = self.upload_read(identity, storage_id)? {
            let entry = self.upload_order_key(
                identity,
                held.receipt.is_none(),
                held.created_time,
                storage_id,
            )?;
            let queue = self.uploads_by_claim(identity)?;
            self.queue_delete(&queue, entry)?;
            let key = self.upload_key(identity, storage_id);
            self.delete(key?);
            self.count_add(identity, Count::Uploads, -1)?;
        }
        Ok(())
    }

    fn uploads_ordered(
        &mut self,
        identity: &str,
        after: Option<&UploadPlace>,
        visit: &mut dyn FnMut(PendingUpload) -> bool,
    ) -> Result<(), StorageError> {
        let queue = self.uploads_by_claim(identity)?;
        let mut after = after
            .map(|place| {
                self.upload_order_key(
                    identity,
                    place.unposted,
                    place.created_time,
                    &place.local_storage_id,
                )
            })
            .transpose()?;
        loop {
            let mut ids = Vec::new();
            let mut last = None;
            self.queue_range(
                &queue,
                after.as_deref(),
                lsm::Order::Asc,
                64,
                &mut |mut fields, _| {
                    let unposted = fields.int()? != 0;
                    let created_time = fields.int()?;
                    let id = fields.text()?;
                    last = Some((unposted, created_time, id.clone()));
                    ids.push(id);
                    Ok(true)
                },
            )?;
            for id in &ids {
                if let Some(upload) = self.upload_read(identity, id)?
                    && !visit(upload)
                {
                    return Ok(());
                }
            }
            match last {
                Some((unposted, created_time, id)) if ids.len() == 64 => {
                    after = Some(self.upload_order_key(identity, unposted, created_time, &id)?);
                }
                _ => return Ok(()),
            }
        }
    }

    pub(crate) fn upload_page(
        &mut self,
        identity: &str,
        after: Option<&str>,
        limit: usize,
    ) -> Result<Vec<PendingUpload>, StorageError> {
        let prefix = self.scoped(Table::Uploads, identity)?;
        let after = after
            .map(|storage_id| {
                self.keyed(Table::Uploads, identity, &[storage_id])
                    .map(Key::into_bytes)
            })
            .transpose()?;
        let mut ids = Vec::new();
        self.range(
            prefix,
            after.as_deref(),
            lsm::Order::Asc,
            limit,
            &mut |mut fields, _| {
                ids.push(fields.text()?);
                Ok(true)
            },
        )?;
        let mut uploads = Vec::with_capacity(ids.len());
        for storage_id in ids {
            uploads.extend(self.upload_read(identity, &storage_id)?);
        }
        Ok(uploads)
    }

    pub(crate) fn upload_first(
        &mut self,
        identity: &str,
        after: Option<&UploadPlace>,
        select: &dyn Fn(&PendingUpload) -> bool,
    ) -> Result<Option<PendingUpload>, StorageError> {
        let mut found = None;
        self.uploads_ordered(identity, after, &mut |upload| {
            if select(&upload) {
                found = Some(upload);
                return false;
            }
            true
        })?;
        Ok(found)
    }

    pub(crate) fn upload_count(&mut self, identity: &str) -> Result<usize, StorageError> {
        self.count_read(identity, Count::Uploads)
    }

    pub(crate) fn upload_has(&mut self, identity: &str) -> Result<bool, StorageError> {
        Ok(self.count_read(identity, Count::Uploads)? > 0)
    }

    pub(crate) fn upload_complete(
        &mut self,
        identity: &str,
        storage_id: &str,
        owner: [u8; 16],
    ) -> Result<bool, StorageError> {
        let claimed = self
            .upload_read(identity, storage_id)?
            .is_some_and(|upload| upload.lease.held(owner));
        if claimed {
            self.upload_delete(identity, storage_id)?;
        }
        Ok(claimed)
    }

    fn downloads(&self, identity: &str) -> Result<Queue, StorageError> {
        Ok(self.queue(self.scoped(Table::Downloads, identity)?))
    }

    fn download_key(&self, identity: &str, storage_id: &str) -> Result<Vec<u8>, StorageError> {
        Ok(self
            .keyed(Table::Downloads, identity, &[storage_id])?
            .into_bytes())
    }

    pub(crate) fn download_write(
        &mut self,
        identity: &str,
        storage_id: &str,
        awaited: bool,
    ) -> Result<(), StorageError> {
        let key = self.download_key(identity, storage_id)?;
        let queue = self.downloads(identity)?;
        if awaited {
            self.queue_write(&queue, key, &|record| record)
        } else {
            self.queue_delete(&queue, key)
        }
    }

    pub(crate) fn download_page(
        &mut self,
        identity: &str,
        after: Option<&str>,
        limit: usize,
    ) -> Result<Vec<PendingDownload>, StorageError> {
        let queue = self.downloads(identity)?;
        let after = after
            .map(|storage_id| self.download_key(identity, storage_id))
            .transpose()?;
        let mut ids = Vec::new();
        self.queue_range(
            &queue,
            after.as_deref(),
            lsm::Order::Asc,
            limit,
            &mut |mut fields, _| {
                ids.push(fields.text()?);
                Ok(true)
            },
        )?;
        let mut downloads = Vec::with_capacity(ids.len());
        for local_storage_id in ids {
            if let Some(FileMetadata {
                sha256,
                size,
                state: FileState::Awaited { url, .. },
                ..
            }) = self.file_read(identity, &local_storage_id)?
            {
                downloads.push(PendingDownload {
                    local_storage_id,
                    sha256,
                    size,
                    url,
                });
            }
        }
        Ok(downloads)
    }

    pub(crate) fn files_told(
        &mut self,
        identity: &str,
        key: &str,
        position: Option<&str>,
    ) -> Result<Vec<(String, HostedFile)>, StorageError> {
        let mut prefix = self.keyed(Table::FileHolders, identity, &[key])?;
        if let Some(position) = position {
            prefix = prefix.text(position);
        }
        let mut out = Vec::new();
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, value| {
                if position.is_none() {
                    fields.text()?;
                }
                out.push((fields.text()?, hosted_decode(value)?));
                Ok(true)
            },
        )?;
        Ok(out)
    }

    pub(crate) fn file_told_write(
        &mut self,
        identity: &str,
        part: (&str, &str),
        (storage_id, file): (&str, &HostedFile),
    ) -> Result<(), StorageError> {
        let [told, holder] = self.file_holder_keys(identity, part, (storage_id, file))?;
        self.write(told, hosted_encode(file));
        self.write(holder, Vec::new());
        Ok(())
    }

    pub(crate) fn file_told_delete(
        &mut self,
        identity: &str,
        part: (&str, &str),
        (storage_id, file): (&str, &HostedFile),
    ) -> Result<(), StorageError> {
        for key in self.file_holder_keys(identity, part, (storage_id, file))? {
            self.delete(key);
        }
        Ok(())
    }

    fn file_told_key(
        &self,
        identity: &str,
        (key, position): (&str, &str),
        storage_id: &str,
    ) -> Result<Vec<u8>, StorageError> {
        Ok(self
            .keyed(Table::FileHolders, identity, &[key, position, storage_id])?
            .into_bytes())
    }

    fn file_holder_keys(
        &self,
        identity: &str,
        part: (&str, &str),
        (storage_id, file): (&str, &HostedFile),
    ) -> Result<[Vec<u8>; 2], StorageError> {
        Ok([
            self.file_told_key(identity, part, storage_id)?,
            self.keyed(Table::FileHoldersByFile, identity, &[storage_id])?
                .int(class(file))
                .text(part.0)
                .text(part.1)
                .into_bytes(),
        ])
    }

    /// docs/spec/files/hosted.yaml, Rows, Dated
    pub(crate) fn file_told(
        &mut self,
        identity: &str,
        storage_id: &str,
    ) -> Result<Option<HostedFile>, StorageError> {
        let prefix = self.keyed(Table::FileHoldersByFile, identity, &[storage_id])?;
        let Some(mut told) = self.file_teller(identity, storage_id, prefix.clone())? else {
            return Ok(None);
        };
        if told.created_time.is_none() && told.served.is_some() {
            told.created_time = self
                .file_teller(identity, storage_id, prefix.int(DESCRIBED))?
                .and_then(|described| described.created_time);
        }
        Ok(Some(told))
    }

    fn file_teller(
        &mut self,
        identity: &str,
        storage_id: &str,
        prefix: Key,
    ) -> Result<Option<HostedFile>, StorageError> {
        let whole = self
            .keyed(Table::FileHoldersByFile, identity, &[storage_id])?
            .into_bytes()
            .len()
            == prefix.as_bytes().len();
        let mut teller = None;
        self.range(prefix, None, lsm::Order::Asc, 1, &mut |mut fields, _| {
            if whole {
                fields.int()?;
            }
            teller = Some((fields.text()?, fields.text()?));
            Ok(false)
        })?;
        teller
            .map(|(key, position)| {
                let key = self.file_told_key(identity, (&key, &position), storage_id)?;
                self.read(key)?
                    .map(|bytes| hosted_decode(&bytes))
                    .transpose()?
                    .ok_or_else(|| StorageError::corrupt("a file's holder", String::new()))
            })
            .transpose()
    }
}
