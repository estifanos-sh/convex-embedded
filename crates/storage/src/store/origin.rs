use super::{origin_hash, origin_key, OriginKind, RowHead, StorageError, Txn, ORIGIN_FLAGS_NONE};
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
        self.origin_remote_projection_payload_write(head, Origin::projection_payload(head, row))
    }

    /// Keeps the row the deployment accepted for `head`'s row, made into `payload` before the
    /// row moved, while a pending local write stands on the row; once none does, the documents
    /// hold that row and the record goes.
    pub(super) fn origin_remote_projection_payload_write(
        &self,
        head: &RowHead,
        payload: Vec<u8>,
    ) -> Result<(), StorageError> {
        let key = origin_key(&[head.table.as_bytes(), head.local_document_id.as_bytes()]);
        if self.row_has_pending_edit(&head.table, &head.local_document_id)? {
            self.origin_write(OriginKind::RemoteProjection, &key, payload)
        } else {
            self.origin_delete(OriginKind::RemoteProjection, &key)
        }
    }

    /// Before a local write first stands on synced row `local_id` of `table`, keeps the row the
    /// documents hold, which is the one the deployment last accepted.
    pub(super) fn origin_base_capture(
        &self,
        table: &str,
        local_id: &str,
    ) -> Result<(), StorageError> {
        if self.row_has_pending_edit(table, local_id)? {
            return Ok(());
        }
        let Some(head) = self.remote_doc_read(table, local_id)? else {
            return Ok(());
        };
        let row = self.documents_accepted_row(&head)?;
        self.origin_write(
            OriginKind::RemoteProjection,
            &origin_key(&[table.as_bytes(), local_id.as_bytes()]),
            Origin::projection_payload(&head, row.as_ref()),
        )
    }

    /// Forgets the accepted row of `table`'s row `local_id` once no pending write stands on it.
    pub(super) fn origin_base_forget(
        &self,
        table: &str,
        local_id: &str,
    ) -> Result<(), StorageError> {
        self.origin_delete(
            OriginKind::RemoteProjection,
            &origin_key(&[table.as_bytes(), local_id.as_bytes()]),
        )
    }

    /// The row the documents hold for a synced row no pending write stands on, as the deployment
    /// delivered it: its plain fields, its creation time and the deployment's id.
    fn documents_accepted_row(&self, head: &RowHead) -> Result<Option<value::Value>, StorageError> {
        let table = self.store().runtime(&head.table)?;
        let Some(doc) =
            self.documents(&table, |documents| documents.read(&head.local_document_id))?
        else {
            return Ok(None);
        };
        let mut fields = table.layout.data.decode(doc.data())?;
        fields.insert(
            "_id".to_owned(),
            value::Value::String(head.server_document_id.clone()),
        );
        fields.insert(
            "_creationTime".to_owned(),
            value::Value::Float64(doc.creation_time()),
        );
        Ok(Some(value::Value::Object(fields)))
    }

    /// The row the server last accepted for `table`'s row `local_id`: the one its origin record
    /// keeps while a pending write stands on the row, else the one the documents hold.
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
        drop(identity);
        if let Some(record) = record {
            return match Origin::decode(record.kind, &record.payload)? {
                Origin::RemoteProjection { row, .. } => Ok(row),
                _ => Ok(None),
            };
        }
        match self.remote_doc_read(table, local_id)? {
            Some(head) => self.documents_accepted_row(&head),
            None => Ok(None),
        }
    }
}
