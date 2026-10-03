use super::{hex, FieldAt, MergeWriterReservation, MergeWriterState, StorageError, Txn};

impl Txn<'_> {
    pub(super) fn merge_fork_replica(&self) -> Result<String, StorageError> {
        if let Some(replica_id) = *self.store().replica_id.lock() {
            return Ok(hex(&replica_id));
        }
        let bytes = self.read_replica()?.ok_or_else(|| {
            StorageError::IncompatibleStore(
                "durable replica identity is missing; the store was preserved".to_owned(),
            )
        })?;
        Ok(hex(&replica_id_decode(&bytes)?))
    }

    pub(super) fn merge_writer_state_read(
        &self,
        at: &FieldAt<'_>,
        epoch: i64,
    ) -> Result<Option<MergeWriterState>, StorageError> {
        let key = MergeWriterState::key(&self.identity_key.read(), at, epoch);
        if let Some(reserved) = self.store().merge_writer_reserved.lock().get(&key) {
            return Ok(Some(reserved.clone()));
        }
        self.bootstrap_read(&key)?
            .map(|encoded| MergeWriterState::decode(&encoded))
            .transpose()
    }

    /// Advance a field's writer past a locally authored group as its effect is appended, in the
    /// caller's transaction. Reservation never advances the counter by itself: a group whose
    /// effect never lands, because its mutation was refused or abandoned, spends no counter, so
    /// the next group still names its predecessor and the actor chain stays unbroken.
    pub(super) fn merge_writer_state_persist(
        &self,
        at: &FieldAt<'_>,
        epoch: i64,
        payload: &[u8],
    ) -> Result<(), StorageError> {
        let identity_key = self.identity_key.read();
        let key = MergeWriterState::key(&identity_key, at, epoch);
        let Some(mut state) = self.merge_writer_state_read(at, epoch)? else {
            return Ok(());
        };
        let Ok(group) = merge::decode_group(payload) else {
            return Ok(());
        };
        if group.actor_id != hex(&state.actor) {
            return Ok(());
        }
        let counter = group
            .counter
            .parse::<u64>()
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        if state.next_counter.is_some_and(|next| next > counter) {
            return Ok(());
        }
        state.next_counter = counter.checked_add(1);
        self.write_bootstrap(&key, &state.encode())?;
        self.write_bootstrap(
            &MergeWriterState::binding(&identity_key, &state.actor),
            key.as_bytes(),
        )?;
        self.merge_writer_state_stage(key, state);
        Ok(())
    }

    pub(super) fn merge_writer_state_write(
        &self,
        at: &FieldAt<'_>,
        epoch: i64,
        state: &MergeWriterState,
    ) -> Result<(), StorageError> {
        let identity_key = self.identity_key.read();
        let key = MergeWriterState::key(&identity_key, at, epoch);
        self.write_bootstrap(&key, &state.encode())?;
        self.write_bootstrap(
            &MergeWriterState::binding(&identity_key, &state.actor),
            key.as_bytes(),
        )?;
        self.merge_writer_state_stage(key, state.clone());
        Ok(())
    }

    /// Replace a field's reserved writer state, remembering what it replaced for a rollback.
    fn merge_writer_state_stage(&self, key: String, state: MergeWriterState) {
        let previous = self
            .store()
            .merge_writer_reserved
            .lock()
            .insert(key.clone(), state);
        self.store()
            .merge_writer_staged
            .lock()
            .push((key, previous));
    }

    pub(super) fn merge_writer_rotate(
        &self,
        at: &FieldAt<'_>,
        epoch: i64,
    ) -> Result<(), StorageError> {
        self.merge_writer_state_write(
            at,
            epoch,
            &MergeWriterState {
                actor: MergeWriterState::actor()?,
                next_counter: Some(0),
            },
        )
    }

    /// Whether the active identity partition bound `actor_id` to a field other than `at` at
    /// `epoch`. An actor writes exactly one field, so its groups belong to that field alone.
    pub(super) fn merge_actor_bound_elsewhere(
        &self,
        at: &FieldAt<'_>,
        epoch: i64,
        actor_id: &str,
    ) -> Result<bool, StorageError> {
        let identity_key = self.identity_key.read();
        let key = MergeWriterState::key(&identity_key, at, epoch);
        if self
            .store()
            .merge_writer_reserved
            .lock()
            .iter()
            .any(|(bound, state)| bound != &key && hex(&state.actor) == actor_id)
        {
            return Ok(true);
        }
        let Some(actor) = crate::field::actor_id_bytes(actor_id) else {
            return Ok(false);
        };
        Ok(self
            .bootstrap_read(&MergeWriterState::binding(&identity_key, &actor))?
            .is_some_and(|bound| bound != key.as_bytes()))
    }

    /// Bind a received group's actor to the field it lands in, or refuse it as `foreignField` when
    /// this store already bound the actor to another field. An actor writes one field, so the
    /// first field a store sees it in is its field for every later ingest.
    pub(super) fn merge_actor_bind(
        &self,
        at: &FieldAt<'_>,
        epoch: i64,
        actor_id: &str,
    ) -> Result<(), StorageError> {
        if self.merge_actor_bound_elsewhere(at, epoch, actor_id)? {
            return Err(StorageError::Inadmissible(merge::Refusal::ForeignField));
        }
        let Some(actor) = crate::field::actor_id_bytes(actor_id) else {
            return Ok(());
        };
        let identity_key = self.identity_key.read();
        let binding = MergeWriterState::binding(&identity_key, &actor);
        if self.bootstrap_read(&binding)?.is_none() {
            let key = MergeWriterState::key(&identity_key, at, epoch);
            self.write_bootstrap(&binding, key.as_bytes())?;
        }
        Ok(())
    }

    pub(super) fn merge_writer_reserve_field(
        &self,
        at: &FieldAt<'_>,
        kind: crate::types::MergeFieldKind,
    ) -> Result<MergeWriterReservation, StorageError> {
        self.atomic(|| self.merge_writer_reserve_field_in_transaction(at, kind))
    }

    pub(super) fn merge_writer_reserve_field_in_transaction(
        &self,
        at: &FieldAt<'_>,
        kind: crate::types::MergeFieldKind,
    ) -> Result<MergeWriterReservation, StorageError> {
        let manifest = self.ensure_merge_manifest_for(at, kind)?;
        self.merge_writer_reserve_at(at, manifest.epoch)
    }

    /// The writer's next group at `epoch`, without writing the field's manifest: a field whose
    /// row holds a plain value keeps it unseeded until its first edit commits.
    pub(super) fn merge_writer_reserve_at(
        &self,
        at: &FieldAt<'_>,
        epoch: i64,
    ) -> Result<MergeWriterReservation, StorageError> {
        let state = if let Some(state) = self.merge_writer_state_read(at, epoch)? {
            state
        } else {
            let state = MergeWriterState {
                actor: MergeWriterState::actor()?,
                next_counter: Some(0),
            };
            self.merge_writer_state_stage(
                MergeWriterState::key(&self.identity_key.read(), at, epoch),
                state.clone(),
            );
            state
        };
        let counter = state.next_counter.ok_or_else(|| {
            StorageError::Unsatisfiable("merge actor counter exhausted".to_owned())
        })?;
        let actor_id = hex(&state.actor);
        Ok(MergeWriterReservation {
            actor_id,
            counter,
            epoch,
        })
    }

    pub(super) fn read_replica_for_identity(
        &self,
        identity_key: &str,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        self.driver
            .keys(&mut |keys| keys.replica_read(identity_key))
    }

    pub(super) fn read_replica(&self) -> Result<Option<Vec<u8>>, StorageError> {
        self.read_replica_for_identity(&self.identity_key.read())
    }

    pub(super) fn write_replica_for_identity(
        &self,
        identity_key: &str,
        replica_id: [u8; 16],
    ) -> Result<(), StorageError> {
        self.driver.keys(&mut |keys| {
            keys.replica_write(identity_key, &replica_id);
            Ok(())
        })
    }

    pub(super) fn ensure_replica_for_identity(
        &self,
        identity_key: &str,
    ) -> Result<[u8; 16], StorageError> {
        if let Some(bytes) = self.read_replica_for_identity(identity_key)? {
            let replica_id = replica_id_decode(&bytes)?;
            return Ok(replica_id);
        }
        let replica_id = replica_id_create()?;
        self.write_replica_for_identity(identity_key, replica_id)?;
        Ok(replica_id)
    }

    pub(super) fn replica_rotate(&self) -> Result<[u8; 16], StorageError> {
        let replica_id = replica_id_create()?;
        let identity_key = self.identity_key.read();
        if let Some(left) = self.read_replica_for_identity(&identity_key)? {
            self.driver.keys(&mut |keys| {
                keys.retired_write(&identity_key, &left);
                Ok(())
            })?;
        }
        self.write_replica_for_identity(&identity_key, replica_id)?;
        *self.store().replica_id.lock() = Some(replica_id);
        Ok(replica_id)
    }

    pub(super) fn replica_id(&self) -> Result<[u8; 16], StorageError> {
        if let Some(replica_id) = *self.store().replica_id.lock() {
            return Ok(replica_id);
        }
        let replica_id = self.ensure_replica_for_identity(&self.identity_key.read())?;
        *self.store().replica_id.lock() = Some(replica_id);
        Ok(replica_id)
    }
}

pub(crate) fn replica_id_decode(bytes: &[u8]) -> Result<[u8; 16], StorageError> {
    let replica: [u8; 16] = bytes.try_into().map_err(|_| {
        StorageError::IncompatibleStore(format!(
            "durable replica identity has invalid width {}; the store was preserved",
            bytes.len()
        ))
    })?;
    if replica == [0; 16] {
        return Err(StorageError::IncompatibleStore(
            "durable replica identity is all zero; the store was preserved".to_owned(),
        ));
    }
    Ok(replica)
}

pub(crate) fn replica_id_create() -> Result<[u8; 16], StorageError> {
    for _ in 0..16 {
        let replica = *uuid::Uuid::new_v4().as_bytes();
        if replica != [0; 16] {
            return Ok(replica);
        }
    }
    Err(StorageError::Unsatisfiable(
        "durable replica identity entropy exhausted".to_owned(),
    ))
}
