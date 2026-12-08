//! Stored files, pending uploads and pending downloads, each `[table][identity][storage id]` → its
//! metadata, a file also under `[FilesByCreated][identity][created time][storage id]` → empty; and
//! the hosted files each row of a held page names, `[FileHolders][identity][subscription][table]
//! [server id][server storage id]` → empty, with `[FileHoldersByFile][identity][server storage id]
//! [subscription][table][server id]` → empty, so a file finds the pages holding it.

use super::Keys;
use super::counts::Count;
use super::fronts::Queue;
use super::key::Key;
use super::record::{Record, Values};
use super::table::Table;
use crate::error::StorageError;
use crate::types::Walk;
use crate::types::{
    FileMetadata, HostedFile, Lease, PendingDownload, PendingUpload, RemoteMember, UploadPlace,
    UploadReceipt,
};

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
        .into_bytes()
}

fn upload_decode(local_storage_id: String, bytes: &[u8]) -> Result<PendingUpload, StorageError> {
    let mut values = Values::new(bytes);
    let sha256 = values.text()?;
    let size = values.int()?;
    let content_type = values.opt_text()?;
    let lease = Lease::decode(values.opt_bytes()?).ok_or(StorageError::Decode {
        expected: "upload lease",
        index: 0,
        got: String::new(),
    })?;
    let receipt = values
        .opt_bytes()?
        .map(|bytes| {
            UploadReceipt::decode(bytes).ok_or(StorageError::Decode {
                expected: "upload receipt",
                index: 0,
                got: String::new(),
            })
        })
        .transpose()?;
    Ok(PendingUpload {
        local_storage_id,
        sha256,
        size,
        content_type,
        lease,
        receipt,
        created_time: values.int()?,
        updated_time: values.int()?,
    })
}

fn download_columns(record: Record, download: &PendingDownload) -> Record {
    let file = &download.file;
    record
        .text(&download.storage_id)
        .text(&file.sha256)
        .int(file.size)
        .opt_text(file.content_type.as_deref())
        .int(file.created_time)
        .text(&file.url)
}

fn download_decode(
    local_storage_id: String,
    bytes: &[u8],
) -> Result<PendingDownload, StorageError> {
    let mut values = Values::new(bytes);
    Ok(PendingDownload {
        local_storage_id,
        storage_id: values.text()?,
        file: HostedFile {
            sha256: values.text()?,
            size: values.int()?,
            content_type: values.opt_text()?,
            created_time: values.int()?,
            url: values.text()?,
        },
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
        self.read(&self.file_key(identity, storage_id)?)?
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
        let entry = self.file_order_key(identity, file.created_time, &file.storage_id)?;
        self.write(entry, Vec::new());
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
            let entry = self.file_order_key(identity, held.created_time, storage_id);
            self.delete(entry?);
            let key = self.file_key(identity, storage_id);
            self.delete(key?);
        }
        Ok(())
    }

    /// Up to `limit` files of `identity` in `order` of the creation-time index (`created`) or of
    /// id, strictly past `after`: a creation time and an id, or a creation time alone, which in
    /// that index stands before every file created then.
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
        self.read(&self.upload_key(identity, storage_id)?)?
            .map(|bytes| upload_decode(storage_id.to_owned(), &bytes))
            .transpose()
    }

    /// Records a new upload; one already held under its id is refused.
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

    /// An upload's place in claim order. One holding a receipt comes first: its reservation is
    /// its replica's one open reservation, which the next reservation would retire.
    /// `identity`'s uploads in claim order.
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

    /// Hands `identity`'s uploads past `after` to `visit` in claim order (those holding a receipt
    /// first, then by creation time and id) until it answers `false`.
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

    /// Up to `limit` uploads of `identity` past the upload `after`, by local storage id.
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

    /// The first upload of `identity` past `after` in claim order that `select` admits.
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

    /// Deletes the upload `owner` holds claimed; answers whether it did.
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

    pub(crate) fn download_read(
        &mut self,
        identity: &str,
        storage_id: &str,
    ) -> Result<Option<PendingDownload>, StorageError> {
        self.read(&self.download_key(identity, storage_id)?)?
            .map(|bytes| download_decode(storage_id.to_owned(), &bytes))
            .transpose()
    }

    pub(crate) fn download_write(
        &mut self,
        identity: &str,
        download: &PendingDownload,
    ) -> Result<(), StorageError> {
        let key = self.download_key(identity, &download.local_storage_id)?;
        let queue = self.downloads(identity)?;
        self.queue_write(&queue, key, &|record| download_columns(record, download))
    }

    pub(crate) fn download_delete(
        &mut self,
        identity: &str,
        storage_id: &str,
    ) -> Result<(), StorageError> {
        let key = self.download_key(identity, storage_id)?;
        let queue = self.downloads(identity)?;
        self.queue_delete(&queue, key)
    }

    /// Up to `limit` downloads of `identity` past the download `after`, by local storage id.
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
        let mut downloads = Vec::new();
        self.queue_range(
            &queue,
            after.as_deref(),
            lsm::Order::Asc,
            limit,
            &mut |mut fields, value| {
                downloads.push(download_decode(fields.text()?, value)?);
                Ok(true)
            },
        )?;
        Ok(downloads)
    }

    /// The deployment's ids of the files `subscription` names.
    /// The hosted files the row `member` names as `subscription` holds it.
    pub(crate) fn file_row_holdings(
        &mut self,
        identity: &str,
        subscription: &str,
        member: &RemoteMember,
    ) -> Result<Vec<String>, StorageError> {
        let prefix = self.keyed(
            Table::FileHolders,
            identity,
            &[subscription, &member.table, &member.server_document_id],
        )?;
        let mut out = Vec::new();
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                out.push(fields.text()?);
                Ok(true)
            },
        )?;
        Ok(out)
    }

    /// Every row `subscription` holds a file for, with the file.
    pub(crate) fn file_holdings(
        &mut self,
        identity: &str,
        subscription: &str,
    ) -> Result<Vec<(RemoteMember, String)>, StorageError> {
        let prefix = self.keyed(Table::FileHolders, identity, &[subscription])?;
        let mut out = Vec::new();
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                let table = fields.text()?;
                let server_document_id = fields.text()?;
                out.push((
                    RemoteMember {
                        table,
                        server_document_id,
                    },
                    fields.text()?,
                ));
                Ok(true)
            },
        )?;
        Ok(out)
    }

    pub(crate) fn file_holder_write(
        &mut self,
        identity: &str,
        subscription: &str,
        member: &RemoteMember,
        file: &str,
    ) -> Result<(), StorageError> {
        let (table, row) = (member.table.as_str(), member.server_document_id.as_str());
        let key = self
            .keyed(
                Table::FileHolders,
                identity,
                &[subscription, table, row, file],
            )?
            .into_bytes();
        self.write(key, Vec::new());
        let key = self
            .keyed(
                Table::FileHoldersByFile,
                identity,
                &[file, subscription, table, row],
            )?
            .into_bytes();
        self.write(key, Vec::new());
        Ok(())
    }

    pub(crate) fn file_holder_delete(
        &mut self,
        identity: &str,
        subscription: &str,
        member: &RemoteMember,
        file: &str,
    ) -> Result<(), StorageError> {
        let (table, row) = (member.table.as_str(), member.server_document_id.as_str());
        let key = self
            .keyed(
                Table::FileHolders,
                identity,
                &[subscription, table, row, file],
            )?
            .into_bytes();
        self.delete(key);
        let key = self
            .keyed(
                Table::FileHoldersByFile,
                identity,
                &[file, subscription, table, row],
            )?
            .into_bytes();
        self.delete(key);
        Ok(())
    }

    /// The first row a page names the deployment's file `file` in.
    pub(crate) fn file_holder_first(
        &mut self,
        identity: &str,
        file: &str,
    ) -> Result<Option<RemoteMember>, StorageError> {
        let prefix = self.keyed(Table::FileHoldersByFile, identity, &[file])?;
        let mut first = None;
        self.range(prefix, None, lsm::Order::Asc, 1, &mut |mut fields, _| {
            fields.text()?;
            let table = fields.text()?;
            first = Some(RemoteMember {
                table,
                server_document_id: fields.text()?,
            });
            Ok(false)
        })?;
        Ok(first)
    }

    /// Whether any page names the deployment's file `file`.
    pub(crate) fn file_held(&mut self, identity: &str, file: &str) -> Result<bool, StorageError> {
        let prefix = self.keyed(Table::FileHoldersByFile, identity, &[file])?;
        self.held(&prefix)
    }
}
