use super::{
    origin_hash, origin_key, CommitOptions, CommitResult, Digest, FileMetadata, IdMapping,
    MutationCall, MutationStatus, OriginKind, PendingUpload, RemoteMember, ResultEntry, RowHead,
    ScheduledJob, Sha256, StorageError, Txn, ORIGIN_FLAGS_NONE,
};
use crate::types::{Origin, OriginRecord};

impl Txn<'_> {
    pub(super) fn origin_write(
        &self,
        kind: OriginKind,
        record_key: &[u8],
        payload: &[u8],
    ) -> Result<(), StorageError> {
        self.origin_write_for_identity(&self.identity_key.read(), kind, record_key, payload)
    }

    pub(super) fn origin_write_for_identity(
        &self,
        identity_key: &str,
        kind: OriginKind,
        record_key: &[u8],
        payload: &[u8],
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
        payload: &[u8],
    ) -> Result<(), StorageError> {
        let kind = kind as i64;
        let payload_hash = origin_hash(identity_key, kind, record_key, ORIGIN_FLAGS_NONE, payload);
        self.origin_record_write(
            generation,
            &OriginRecord {
                identity_key: identity_key.to_owned(),
                kind,
                record_key: record_key.to_vec(),
                flags: ORIGIN_FLAGS_NONE,
                payload: payload.to_vec(),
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
            keys.origin_write(generation, record);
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
            keys.origin_delete(keys.generation, &identity, kind as i64, record_key);
            Ok(())
        })
    }

    pub(super) fn origin_record_put(
        &self,
        record_key: &[u8],
        origin: &Origin,
    ) -> Result<(), StorageError> {
        self.origin_write(origin.kind(), record_key, &origin.encode())
    }

    pub(super) fn origin_remote_projection_write(
        &self,
        head: &RowHead,
    ) -> Result<(), StorageError> {
        self.origin_record_put(
            &origin_key(&[head.table.as_bytes(), head.local_document_id.as_bytes()]),
            &Origin::RemoteProjection(head.clone()),
        )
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
                member.server_document_id.as_bytes(),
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
                identity_key: identity_key.clone(),
                kind: kind as i64,
                record_key,
                flags: ORIGIN_FLAGS_NONE,
                payload,
                payload_hash,
            });
        }
        self.driver.keys(&mut |keys| {
            for record in &records {
                keys.origin_write(generation, record);
            }
            Ok(())
        })
    }

    pub(super) fn origin_remote_result_write(
        &self,
        entry: &ResultEntry,
    ) -> Result<(), StorageError> {
        self.origin_record_put(entry.key.as_bytes(), &Origin::RemoteResult(entry.clone()))
    }

    pub(super) fn origin_local_field_write(
        &self,
        table: &str,
        id: &str,
        field: &str,
        value: &str,
    ) -> Result<(), StorageError> {
        self.origin_record_put(
            &origin_key(&[table.as_bytes(), id.as_bytes(), field.as_bytes()]),
            &Origin::LocalField {
                table: table.to_owned(),
                id: id.to_owned(),
                field: field.to_owned(),
                value: value.to_owned(),
            },
        )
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

    pub(super) fn origin_blob_write(
        &self,
        metadata: &FileMetadata,
        bytes: &[u8],
    ) -> Result<(), StorageError> {
        let bytes_hash = self.origin_payload_write(bytes)?;
        self.origin_record_put(
            metadata.storage_id.as_bytes(),
            &Origin::Blob {
                metadata: metadata.clone(),
                bytes_hash,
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

    pub(super) fn origin_mutation_write(
        &self,
        call: &MutationCall,
        status: MutationStatus,
        result: Option<&str>,
        error: Option<&str>,
        commit_seq: Option<i64>,
    ) -> Result<(), StorageError> {
        self.origin_record_put(
            call.mutation_id.as_bytes(),
            &Origin::Mutation {
                call: call.clone(),
                status,
                result: result.map(str::to_owned),
                error: error.map(str::to_owned),
                commit_seq,
            },
        )
    }

    #[inline(never)]
    pub(super) fn origin_committed_mutation_write(
        &self,
        options: &CommitOptions,
        result: &CommitResult,
    ) -> Result<(), StorageError> {
        let Some(mutation_id) = options.mutation_id() else {
            return Ok(());
        };
        let call = self.mutation_call(mutation_id)?.ok_or_else(|| {
            StorageError::Unsatisfiable("committed mutation call missing".to_owned())
        })?;
        self.origin_mutation_write(
            &call,
            MutationStatus::Committed,
            options.mutation_result(),
            None,
            Some(result.commit_seq),
        )
    }

    pub(super) fn origin_payload_write(&self, bytes: &[u8]) -> Result<Vec<u8>, StorageError> {
        let hash = Sha256::digest(bytes).to_vec();
        self.driver.keys(&mut |keys| {
            keys.origin_payload_write(&hash, bytes);
            Ok(())
        })?;
        Ok(hash)
    }
}
