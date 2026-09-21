#[cfg(any(test, feature = "testkit"))]
use super::MERGE_WRITER_RECORD_BYTES;
use super::{
    blob_at, create_merge_actor, create_replica_id, decode_merge_writer_record,
    encode_merge_writer_record, hex, lock, merge_writer_key, replica_id_from_bytes, sql,
    text_value, EmbeddedStore, MergeWriterReservation, MergeWriterState, StorageError, Value,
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
        let identity_key = self.identity_key.read();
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
        let identity_key = self.identity_key.read();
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
        let key = merge_writer_key(&self.identity_key.read(), table, row_id, field, epoch);
        if let Some(reserved) = lock(&self.merge_writer_reserved).get(&key) {
            return Ok(Some(reserved.clone()));
        }
        self.bootstrap_read_unlocked(&key)?
            .map(|encoded| decode_merge_writer_record(&encoded))
            .transpose()
    }

    /// Make the reserved writer state of a field durable, in the caller's transaction. Called
    /// when a locally authored effect on the field is appended, so no counter a persisted effect
    /// carries is reused after a restart.
    pub(super) fn merge_writer_state_persist_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        epoch: i64,
    ) -> Result<(), StorageError> {
        let key = merge_writer_key(&self.identity_key.read(), table, row_id, field, epoch);
        let reserved = lock(&self.merge_writer_reserved).get(&key).cloned();
        let Some(state) = reserved else {
            return Ok(());
        };
        self.write_bootstrap_unlocked(&key, &encode_merge_writer_record(&state))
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
            &self.identity_key.read(),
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
            &self.identity_key.read(),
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
        let key = merge_writer_key(&self.identity_key.read(), table, row_id, field, epoch);
        // Bytes written under the store stand for what a restart would read; the reserved state
        // yields to them the way it would to a reopen.
        lock(&self.merge_writer_reserved).remove(&key);
        self.transaction_unlocked(|| self.write_bootstrap_unlocked(&key, encoded))
    }

    pub(super) fn merge_writer_state_write_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        epoch: i64,
        state: &MergeWriterState,
    ) -> Result<(), StorageError> {
        let key = merge_writer_key(&self.identity_key.read(), table, row_id, field, epoch);
        self.write_bootstrap_unlocked(&key, &encode_merge_writer_record(state))?;
        self.merge_writer_state_stage_unlocked(key, state.clone());
        Ok(())
    }

    /// Replace a field's reserved writer state, remembering what it replaced for a rollback.
    fn merge_writer_state_stage_unlocked(&self, key: String, state: MergeWriterState) {
        let previous = lock(&self.merge_writer_reserved).insert(key.clone(), state);
        lock(&self.merge_writer_staged).push((key, previous));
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
        let actor_id = hex(&state.actor);
        self.merge_writer_state_stage_unlocked(
            merge_writer_key(
                &self.identity_key.read(),
                table,
                row_id,
                field,
                manifest.epoch,
            ),
            state,
        );
        Ok(MergeWriterReservation {
            actor_id,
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
            vec![text_value(identity_key)],
            |row| blob_at(row, 0),
        )
    }

    pub(super) fn read_replica_unlocked(&self) -> Result<Option<Vec<u8>>, StorageError> {
        self.read_replica_for_identity_unlocked(&self.identity_key.read())
    }

    pub(super) fn write_replica_for_identity_unlocked(
        &self,
        identity_key: &str,
        replica_id: [u8; 16],
    ) -> Result<(), StorageError> {
        self.driver.execute(
            sql::replication::write_replica(),
            vec![text_value(identity_key), Value::Blob(replica_id.to_vec())],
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
        let replica_id = self.ensure_replica_for_identity_unlocked(&self.identity_key.read())?;
        *lock(&self.replica_id) = Some(replica_id);
        Ok(replica_id)
    }
}
