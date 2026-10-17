use super::{
    origin_hash, origin_key, FileMetadata, IdMapping, OriginKind, PendingUpload, RemoteMember,
    ResultEntry, RowHead, ScheduledJob, StorageError, Txn, ORIGIN_FLAGS_NONE,
};
use crate::keyspace::hosted::Hosted;
use crate::types::{Origin, OriginRecord};

impl Txn<'_> {
    pub(super) fn origin_write(
        &self,
        kind: OriginKind,
        record_key: &[u8],
        payload: Vec<u8>,
    ) -> Result<(), StorageError> {
        self.origin_write_for_identity(&self.identity_key.read(), kind, record_key, payload)
    }

    pub(super) fn origin_write_for_identity(
        &self,
        identity_key: &str,
        kind: OriginKind,
        record_key: &[u8],
        payload: Vec<u8>,
    ) -> Result<(), StorageError> {
        self.origin_write_for_generation_identity(
            self.driver.generation(),
            identity_key,
            kind,
            record_key,
            payload,
        )
    }

    pub(super) fn origin_write_for_generation_identity(
        &self,
        generation: i64,
        identity_key: &str,
        kind: OriginKind,
        record_key: &[u8],
        payload: Vec<u8>,
    ) -> Result<(), StorageError> {
        let kind = kind as i64;
        let payload_hash = origin_hash(identity_key, kind, record_key, ORIGIN_FLAGS_NONE, &payload);
        self.origin_record_write(
            generation,
            &OriginRecord {
                identity_key: identity_key.to_owned(),
                kind,
                record_key: record_key.to_vec(),
                flags: ORIGIN_FLAGS_NONE,
                payload,
                payload_hash,
            },
        )
    }

    #[inline(never)]
    pub(super) fn origin_record_write(
        &self,
        generation: i64,
        record: &OriginRecord,
    ) -> Result<(), StorageError> {
        self.driver.keys(&mut |keys| {
            keys.origin_write(generation, record)?;
            Ok(())
        })
    }

    pub(super) fn origin_delete(
        &self,
        kind: OriginKind,
        record_key: &[u8],
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            keys.origin_delete(keys.generation, &identity, kind as i64, record_key)?;
            Ok(())
        })
    }

    pub(super) fn origin_record_put(
        &self,
        record_key: &[u8],
        origin: &Origin,
    ) -> Result<(), StorageError> {
        self.origin_write(origin.kind(), record_key, origin.encode())
    }

    pub(super) fn origin_remote_projection_write(
        &self,
        head: &RowHead,
        row: Option<&value::Value>,
    ) -> Result<(), StorageError> {
        self.origin_write(
            OriginKind::RemoteProjection,
            &origin_key(&[head.table.as_bytes(), head.local_document_id.as_bytes()]),
            Origin::projection_payload(head, row),
        )
    }

    /// Writes a row's origin record from the payload made of it before the row moved.
    pub(super) fn origin_remote_projection_payload_write(
        &self,
        head: &RowHead,
        payload: Vec<u8>,
    ) -> Result<(), StorageError> {
        self.origin_write(
            OriginKind::RemoteProjection,
            &origin_key(&[head.table.as_bytes(), head.local_document_id.as_bytes()]),
            payload,
        )
    }

    /// The row the server last accepted for `table`'s row `local_id`, kept only in its origin
    /// record.
    pub(super) fn origin_accepted_row(
        &self,
        table: &str,
        local_id: &str,
    ) -> Result<Option<value::Value>, StorageError> {
        let identity = self.identity_key.read();
        let record = self.driver.keys(&mut |keys| {
            keys.origin_read(
                keys.generation,
                &identity,
                OriginKind::RemoteProjection as i64,
                &origin_key(&[table.as_bytes(), local_id.as_bytes()]),
            )
        })?;
        let Some(record) = record else {
            return Ok(None);
        };
        match Origin::decode(record.kind, &record.payload)? {
            Origin::RemoteProjection { row, .. } => Ok(row),
            _ => Ok(None),
        }
    }

    pub(super) fn origin_remote_memberships_write(
        &self,
        subscription: &str,
        members: &[RemoteMember],
    ) -> Result<(), StorageError> {
        let generation = self.driver.generation();
        let identity_key = self.identity_key.read();
        let kind = OriginKind::RemoteMembership;
        let mut records = Vec::with_capacity(members.len());
        for member in members {
            let record_key = origin_key(&[
                subscription.as_bytes(),
                member.table.as_bytes(),
                &Hosted::column(&member.server_document_id),
            ]);
            let payload = Origin::RemoteMembership {
                subscription: subscription.to_owned(),
                member: member.clone(),
            }
            .encode();
            let payload_hash = origin_hash(
                &identity_key,
                kind as i64,
                &record_key,
                ORIGIN_FLAGS_NONE,
                &payload,
            );
            records.push(OriginRecord {
                identity_key: identity_key.as_ref().to_owned(),
                kind: kind as i64,
                record_key,
                flags: ORIGIN_FLAGS_NONE,
                payload,
                payload_hash,
            });
        }
        self.driver.keys(&mut |keys| {
            for record in &records {
                keys.origin_write(generation, record)?;
            }
            Ok(())
        })
    }

    /// Writes a retained result's origin record, unless the record already holds exactly it: an
    /// unchanged re-run writes nothing.
    pub(super) fn origin_remote_result_write(
        &self,
        entry: &ResultEntry,
    ) -> Result<(), StorageError> {
        let payload = Origin::result_payload(entry);
        let identity = self.identity_key.read();
        let kind = OriginKind::RemoteResult as i64;
        let part = entry.part();
        let key = part.as_bytes();
        let hash = origin_hash(&identity, kind, key, ORIGIN_FLAGS_NONE, &payload);
        let stored = self
            .driver
            .keys(&mut |keys| keys.origin_hash_read(keys.generation, &identity, kind, key))?;
        if stored.as_deref() == Some(hash.as_slice()) {
            return Ok(());
        }
        self.origin_write(OriginKind::RemoteResult, key, payload)
    }

    pub(super) fn origin_id_mapping_write(&self, mapping: &IdMapping) -> Result<(), StorageError> {
        self.origin_record_put(
            &origin_key(&[mapping.table.as_bytes(), mapping.local_id.as_bytes()]),
            &Origin::IdMapping(mapping.clone()),
        )
    }

    pub(super) fn origin_schedule_write(&self, job: &ScheduledJob) -> Result<(), StorageError> {
        self.origin_record_put(job.job_id.as_bytes(), &Origin::Schedule(job.clone()))
    }

    pub(super) fn origin_upload_write(&self, upload: &PendingUpload) -> Result<(), StorageError> {
        self.origin_record_put(
            upload.local_storage_id.as_bytes(),
            &Origin::Upload(upload.clone()),
        )
    }

    /// Records a stored file for a migration to rebuild: its metadata, whose digest names the
    /// bytes its hold keeps.
    pub(super) fn origin_blob_write(&self, metadata: &FileMetadata) -> Result<(), StorageError> {
        self.origin_record_put(
            metadata.storage_id.as_bytes(),
            &Origin::Blob {
                metadata: metadata.clone(),
                deleted: false,
            },
        )
    }

    /// Marks the blob record of `storage_id` as a deleted file whose bytes its held upload keeps,
    /// so a migration replays the bytes and the upload but not the file.
    pub(super) fn origin_blob_retire(&self, storage_id: &str) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        let record = self.driver.keys(&mut |keys| {
            keys.origin_read(
                keys.generation,
                &identity,
                OriginKind::Blob as i64,
                storage_id.as_bytes(),
            )
        })?;
        let Some(record) = record else {
            return Ok(());
        };
        let mut origin = Origin::decode(record.kind, &record.payload)?;
        if let Origin::Blob { deleted, .. } = &mut origin {
            *deleted = true;
        }
        self.origin_record_put(storage_id.as_bytes(), &origin)
    }
}
