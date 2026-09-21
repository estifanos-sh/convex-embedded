#[cfg(any(test, feature = "testkit"))]
use super::MERGE_WRITER_RECORD_BYTES;
use super::{
    blob_at, create_merge_actor, create_replica_id, decode_merge_writer_record,
    encode_merge_writer_record, hex, lock, merge_writer_key, replica_id_from_bytes, sql,
    text_value, EmbeddedStore, MergeWriterReservation, MergeWriterState, StorageError, Txn, Value,
};

impl EmbeddedStore {
    #[doc(hidden)]
    pub fn replica_id(&self) -> Result<[u8; 16], StorageError> {
        let txn = self.lock();
        txn.ensure_replica_id()
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn replica_raw_read_for_testkit(&self) -> Result<Option<Vec<u8>>, StorageError> {
        let txn = self.lock();
        txn.read_replica()
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn replica_raw_write_for_testkit(&self, bytes: &[u8]) -> Result<(), StorageError> {
        let txn = self.lock();
        let identity_key = txn.identity_key.read();
        txn.atomic(|| {
            txn.driver.execute(
                sql::replication::write_replica(),
                vec![text_value(identity_key), Value::Blob(bytes.to_vec())],
            )
        })?;
        *lock(&txn.replica_id) = None;
        Ok(())
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn replica_raw_delete_for_testkit(&self) -> Result<(), StorageError> {
        let txn = self.lock();
        let identity_key = txn.identity_key.read();
        txn.atomic(|| {
            txn.driver.execute(
                sql::replication::clear_replicas(),
                vec![text_value(identity_key)],
            )
        })?;
        *lock(&txn.replica_id) = None;
        Ok(())
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn merge_writer_record_read_for_testkit(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        epoch: i64,
    ) -> Result<Option<(Vec<u8>, String)>, StorageError> {
        let txn = self.lock();
        txn.bootstrap_read(&merge_writer_key(
            &txn.identity_key.read(),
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
        let txn = self.lock();
        txn.atomic(|| {
            txn.merge_writer_state_write(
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
        let txn = self.lock();
        txn.bootstrap_read(&merge_writer_key(
            &txn.identity_key.read(),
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
        let txn = self.lock();
        let key = merge_writer_key(&txn.identity_key.read(), table, row_id, field, epoch);
        // Bytes written under the store stand for what a restart would read; the reserved state
        // yields to them the way it would to a reopen.
        lock(&txn.merge_writer_reserved).remove(&key);
        txn.atomic(|| txn.write_bootstrap(&key, encoded))
    }
}

impl Txn<'_> {
    pub(super) fn merge_fork_replica(&self) -> Result<String, StorageError> {
        if let Some(replica_id) = *lock(&self.replica_id) {
            return Ok(hex(&replica_id));
        }
        let bytes = self.read_replica()?.ok_or_else(|| {
            StorageError::IncompatibleStore(
                "durable replica identity is missing; the store was preserved".to_owned(),
            )
        })?;
        Ok(hex(&replica_id_from_bytes(&bytes)?))
    }

    pub(super) fn merge_writer_state_read(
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
        self.bootstrap_read(&key)?
            .map(|encoded| decode_merge_writer_record(&encoded))
            .transpose()
    }

    /// Make the reserved writer state of a field durable, in the caller's transaction. Called
    /// when a locally authored effect on the field is appended, so no counter a persisted effect
    /// carries is reused after a restart.
    pub(super) fn merge_writer_state_persist(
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
        self.write_bootstrap(&key, &encode_merge_writer_record(&state))
    }

    pub(super) fn merge_writer_state_write(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        epoch: i64,
        state: &MergeWriterState,
    ) -> Result<(), StorageError> {
        let key = merge_writer_key(&self.identity_key.read(), table, row_id, field, epoch);
        self.write_bootstrap(&key, &encode_merge_writer_record(state))?;
        self.merge_writer_state_stage(key, state.clone());
        Ok(())
    }

    /// Replace a field's reserved writer state, remembering what it replaced for a rollback.
    fn merge_writer_state_stage(&self, key: String, state: MergeWriterState) {
        let previous = lock(&self.merge_writer_reserved).insert(key.clone(), state);
        lock(&self.merge_writer_staged).push((key, previous));
    }

    pub(super) fn merge_writer_rotate(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        epoch: i64,
    ) -> Result<(), StorageError> {
        self.merge_writer_state_write(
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

    pub(super) fn merge_writer_reserve(
        &self,
        request: &crate::types::MergeRepositoryIntent,
    ) -> Result<MergeWriterReservation, StorageError> {
        self.merge_writer_reserve_field(
            &request.table,
            &request.row_id,
            &request.field,
            request.kind,
        )
    }

    pub(super) fn merge_writer_reserve_field(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        kind: crate::types::MergeFieldKind,
    ) -> Result<MergeWriterReservation, StorageError> {
        self.atomic(|| self.merge_writer_reserve_field_in_transaction(table, row_id, field, kind))
    }

    pub(super) fn merge_writer_reserve_field_in_transaction(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        kind: crate::types::MergeFieldKind,
    ) -> Result<MergeWriterReservation, StorageError> {
        let manifest = self.ensure_merge_manifest_for(table, row_id, field, kind)?;
        let mut state = match self.merge_writer_state_read(table, row_id, field, manifest.epoch)? {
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
        self.merge_writer_state_stage(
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

    pub(super) fn read_replica_for_identity(
        &self,
        identity_key: &str,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        self.driver.run_row(
            sql::replication::read_replica(),
            vec![text_value(identity_key)],
            |row| blob_at(row, 0),
        )
    }

    pub(super) fn read_replica(&self) -> Result<Option<Vec<u8>>, StorageError> {
        self.read_replica_for_identity(&self.identity_key.read())
    }

    pub(super) fn write_replica_for_identity(
        &self,
        identity_key: &str,
        replica_id: [u8; 16],
    ) -> Result<(), StorageError> {
        self.driver.execute(
            sql::replication::write_replica(),
            vec![text_value(identity_key), Value::Blob(replica_id.to_vec())],
        )
    }

    pub(super) fn ensure_replica_for_identity(
        &self,
        identity_key: &str,
    ) -> Result<[u8; 16], StorageError> {
        if let Some(bytes) = self.read_replica_for_identity(identity_key)? {
            let replica_id = replica_id_from_bytes(&bytes)?;
            return Ok(replica_id);
        }
        let replica_id = create_replica_id()?;
        self.write_replica_for_identity(identity_key, replica_id)?;
        Ok(replica_id)
    }

    pub(super) fn ensure_replica_id(&self) -> Result<[u8; 16], StorageError> {
        if let Some(replica_id) = *lock(&self.replica_id) {
            return Ok(replica_id);
        }
        let replica_id = self.ensure_replica_for_identity(&self.identity_key.read())?;
        *lock(&self.replica_id) = Some(replica_id);
        Ok(replica_id)
    }
}
