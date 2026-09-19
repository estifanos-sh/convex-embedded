#[cfg(any(test, feature = "testkit"))]
use super::MERGE_WRITER_RECORD_BYTES;
use super::{
    blob_at, merge_writer_key, create_merge_actor, create_replica_id, decode_merge_writer_record,
    encode_merge_writer_record, hex, lock, replica_id_from_bytes, sql, text_value,
    MergeWriterReservation, MergeWriterState, EmbeddedStore, StorageError, Value,
};

impl EmbeddedStore {
    pub(super) fn merge_fork_replica_unlocked(&self) -> Result<String, StorageError> {
        if let Some(replica_id) = *lock(&self.replica_id) {
            return Ok(hex(&replica_id));
        }
        let bytes = self.read_replica_unlocked()?.ok_or_else(|| {
            StorageError::IncompatibleStore(
                "durable replica identity is missing; the store was preserved".to_owned(),
            )
        })?;
        Ok(hex(&replica_id_from_bytes(&bytes)?))
    }

    #[doc(hidden)]
    pub fn replica_id(&self) -> Result<[u8; 16], StorageError> {
        let _guard = lock(&self.operation_lock);
        self.ensure_replica_id_unlocked()
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn replica_raw_read_for_testkit(&self) -> Result<Option<Vec<u8>>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.read_replica_unlocked()
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn replica_raw_write_for_testkit(&self, bytes: &[u8]) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        let identity_key = self.identity_key.clone();
        self.transaction_unlocked(|| {
            self.driver.execute(
                sql::replication::write_replica(),
                vec![text_value(identity_key), Value::Blob(bytes.to_vec())],
            )
        })?;
        *lock(&self.replica_id) = None;
        Ok(())
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn replica_raw_delete_for_testkit(&self) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        let identity_key = self.identity_key.clone();
        self.transaction_unlocked(|| {
            self.driver.execute(
                sql::replication::clear_replicas(),
                vec![text_value(identity_key)],
            )
        })?;
        *lock(&self.replica_id) = None;
        Ok(())
    }

    pub(super) fn merge_writer_state_read_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        epoch: i64,
    ) -> Result<Option<MergeWriterState>, StorageError> {
        self.bootstrap_read_unlocked(&merge_writer_key(
            &self.identity_key.clone(),
            table,
            row_id,
            field,
            epoch,
        ))?
        .map(|encoded| decode_merge_writer_record(&encoded))
        .transpose()
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn merge_writer_record_read_for_testkit(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        epoch: i64,
    ) -> Result<Option<(Vec<u8>, String)>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.bootstrap_read_unlocked(&merge_writer_key(
            &self.identity_key.clone(),
            table,
            row_id,
            field,
            epoch,
        ))?
        .map(|encoded| {
            decode_merge_writer_record(&encoded)?;
            let checksum =
                u32::from_be_bytes(encoded[MERGE_WRITER_RECORD_BYTES..].try_into().map_err(
                    |_| StorageError::Unsatisfiable("merge writer state is corrupt".to_owned()),
                )?);
            Ok((
                encoded[..MERGE_WRITER_RECORD_BYTES].to_vec(),
                format!("{checksum:08x}"),
            ))
        })
        .transpose()
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn merge_writer_record_write_for_testkit(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        epoch: i64,
        actor: [u8; 16],
        next_counter: Option<u64>,
    ) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| {
            self.merge_writer_state_write_unlocked(
                table,
                row_id,
                field,
                epoch,
                &MergeWriterState {
                    actor,
                    next_counter,
                },
            )
        })
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn merge_writer_record_raw_read_for_testkit(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        epoch: i64,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.bootstrap_read_unlocked(&merge_writer_key(
            &self.identity_key.clone(),
            table,
            row_id,
            field,
            epoch,
        ))
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn merge_writer_record_raw_write_for_testkit(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        epoch: i64,
        encoded: &[u8],
    ) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| {
            self.write_bootstrap_unlocked(
                &merge_writer_key(&self.identity_key.clone(), table, row_id, field, epoch),
                encoded,
            )
        })
    }

    pub(super) fn merge_writer_state_write_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        epoch: i64,
        state: &MergeWriterState,
    ) -> Result<(), StorageError> {
        let encoded = encode_merge_writer_record(state);
        self.write_bootstrap_unlocked(
            &merge_writer_key(&self.identity_key.clone(), table, row_id, field, epoch),
            &encoded,
        )
    }

    pub(super) fn merge_writer_rotate_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        epoch: i64,
    ) -> Result<(), StorageError> {
        self.merge_writer_state_write_unlocked(
            table,
            row_id,
            field,
            epoch,
            &MergeWriterState {
                actor: create_merge_actor()?,
                next_counter: Some(0),
            },
        )
    }

    pub(super) fn merge_writer_reserve_unlocked(
        &self,
        request: &crate::types::MergeRepositoryIntent,
    ) -> Result<MergeWriterReservation, StorageError> {
        self.merge_writer_reserve_field_unlocked(
            &request.table,
            &request.row_id,
            &request.field,
            request.kind,
        )
    }

    pub(super) fn merge_writer_reserve_field_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        kind: crate::types::MergeFieldKind,
    ) -> Result<MergeWriterReservation, StorageError> {
        self.transaction_unlocked(|| {
            self.merge_writer_reserve_field_in_transaction_unlocked(table, row_id, field, kind)
        })
    }

    pub(super) fn merge_writer_reserve_field_in_transaction_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        kind: crate::types::MergeFieldKind,
    ) -> Result<MergeWriterReservation, StorageError> {
        let manifest = self.ensure_merge_manifest_for_unlocked(table, row_id, field, kind)?;
        let mut state =
            match self.merge_writer_state_read_unlocked(table, row_id, field, manifest.epoch)? {
                Some(state) => state,
                None => MergeWriterState {
                    actor: create_merge_actor()?,
                    next_counter: Some(0),
                },
            };
        let counter = state.next_counter.ok_or_else(|| {
            StorageError::Unsatisfiable("merge actor counter exhausted".to_owned())
        })?;
        state.next_counter = counter.checked_add(1);
        self.merge_writer_state_write_unlocked(table, row_id, field, manifest.epoch, &state)?;
        Ok(MergeWriterReservation {
            actor_id: hex(&state.actor),
            counter,
            epoch: manifest.epoch,
        })
    }

    pub(super) fn read_replica_for_identity_unlocked(
        &self,
        identity_key: &str,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        self.driver.run_row(
            sql::replication::read_replica(),
            vec![text_value(identity_key.to_owned())],
            |row| blob_at(row, 0),
        )
    }

    pub(super) fn read_replica_unlocked(&self) -> Result<Option<Vec<u8>>, StorageError> {
        self.read_replica_for_identity_unlocked(&self.identity_key.clone())
    }

    pub(super) fn write_replica_for_identity_unlocked(
        &self,
        identity_key: &str,
        replica_id: [u8; 16],
    ) -> Result<(), StorageError> {
        self.driver.execute(
            sql::replication::write_replica(),
            vec![
                text_value(identity_key.to_owned()),
                Value::Blob(replica_id.to_vec()),
            ],
        )
    }

    pub(super) fn ensure_replica_for_identity_unlocked(
        &self,
        identity_key: &str,
    ) -> Result<[u8; 16], StorageError> {
        if let Some(bytes) = self.read_replica_for_identity_unlocked(identity_key)? {
            let replica_id = replica_id_from_bytes(&bytes)?;
            return Ok(replica_id);
        }
        let replica_id = create_replica_id()?;
        self.write_replica_for_identity_unlocked(identity_key, replica_id)?;
        Ok(replica_id)
    }

    pub(super) fn ensure_replica_id_unlocked(&self) -> Result<[u8; 16], StorageError> {
        if let Some(replica_id) = *lock(&self.replica_id) {
            return Ok(replica_id);
        }
        let replica_id = self.ensure_replica_for_identity_unlocked(&self.identity_key.clone())?;
        *lock(&self.replica_id) = Some(replica_id);
        Ok(replica_id)
    }
}
