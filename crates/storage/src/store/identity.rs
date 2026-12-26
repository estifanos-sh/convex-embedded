use crate::keyspace::bootstrap::Layout;
use crate::keyspace::replicas::ReplicaRecord;
use crate::store::receivers::scoped;
use crate::store::{Clock, IDENTITY_STATE_META, StorageError, Txn};
use crate::types::IdentityState;

scoped! { Identity, Standing }

impl Standing<'_> {
    #[must_use]
    pub fn key(&self) -> String {
        self.store.identity_key.read().as_ref().to_owned()
    }

    #[must_use]
    pub fn named(&self, key: &str) -> bool {
        self.store.identity_key.read().as_ref() == key
    }
}

impl Identity<'_> {
    pub fn read(&self) -> Result<(String, Option<value::Value>), StorageError> {
        let (identity_key, state) = self.state()?;
        Ok((identity_key, state.and_then(|state| state.identity)))
    }

    /// docs/spec/sync/auth/partitions.yaml, Principal
    pub fn user(&self) -> Result<Option<String>, StorageError> {
        Ok(self.state()?.1.and_then(|state| state.user))
    }

    /// docs/spec/sync/auth/partitions.yaml, Principal
    pub fn principal(&self) -> Result<Option<String>, StorageError> {
        self.store.read(principal)
    }

    fn state(&self) -> Result<(String, Option<IdentityState>), StorageError> {
        self.store.read(state)
    }

    pub fn write(
        &self,
        identity_key: &str,
        identity: Option<&value::Value>,
        user: Option<&str>,
    ) -> Result<(), StorageError> {
        self.store.read(|txn| {
            let state = IdentityState {
                identity_key: identity_key.to_owned(),
                identity: identity.cloned(),
                user: user.map(str::to_owned),
            }
            .encode();
            let bootstrapped = txn.store().layout()? == Layout::Bootstrapped;
            let held = txn
                .read_meta_for_identity(&txn.store().selector_key, IDENTITY_STATE_META)?
                .is_some_and(|held| held == state);
            let changed = *txn.identity_key.read() != *identity_key;
            let open = changed || txn.store().replica_id.lock().is_none();
            let (replica_id, highs) = txn.atomic(|| {
                if !held {
                    txn.write_meta_for_identity(
                        &txn.store().selector_key,
                        IDENTITY_STATE_META,
                        &state,
                    )?;
                }
                let replica = bootstrapped
                    .then(|| txn.ensure_replica_for_identity(identity_key, open))
                    .transpose()?
                    .map(|replica| replica.replica());
                let highs = changed
                    .then(|| -> Result<_, StorageError> {
                        Ok((
                            txn.commit_high(identity_key)?,
                            txn.creation_high(identity_key)?,
                        ))
                    })
                    .transpose()?;
                Ok((replica, highs))
            })?;
            let Some((seq, high)) = highs else {
                if let Some(replica_id) = replica_id {
                    *txn.store().replica_id.lock() = Some(replica_id);
                }
                return Ok(());
            };
            txn.identity_key.write(identity_key.into());
            *txn.store().replica_id.lock() = replica_id;
            txn.store().partition_forget();
            let mut clock = txn.store().clock.lock();
            *clock = Clock::new(clock.reading);
            drop(clock);
            txn.store().reset_commit_seq_cache(seq);
            Txn::seed(&mut txn.store().clock.lock(), high);
            Ok(())
        })
    }

    /// docs/spec/storage/outbox.md, Stale; docs/spec/sync/auth/partitions.yaml, Clear;
    /// docs/spec/sync/peers.yaml, Forked
    pub fn clear(&self, rooms: &[(String, sequence::room::Author)]) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            let identity_key = txn.identity_key.read();
            if txn.bootstrap_i64_read(crate::keyspace::bootstrap::ACTIVE_GENERATION_KEY)?
                != Some(txn.driver.generation())
            {
                return Err(StorageError::Unsatisfiable(
                    "cannot clear while a candidate generation is bound".to_owned(),
                ));
            }
            let schema = txn.stored_schema_manifest()?;
            txn.driver.fence(false)?;
            let left = txn.read_replica_for_identity(&identity_key)?;
            let deferred = txn.replica_deferred(&identity_key)?;
            let replica = match (left, &deferred) {
                (Some(left), Some(_)) => left,
                (left, _) => {
                    let id = txn.store().entropy.lock().uuid();
                    ReplicaRecord::new(id, left.map_or(id, |left| left.root))
                }
            };
            let kept = deferred.is_some();
            let replica_id = replica.replica();
            let mut numbered = txn
                .driver
                .keys(&mut |keys| keys.field_replica_read(&identity_key))?;
            numbered.redraw();
            // docs/spec/sync/peers.yaml, Stamp
            let numbered = crate::fields::Replica {
                base: numbered.base,
                draw: numbered.draw,
                drawn: numbered.drawn,
                landed: numbered.landed,
                ..crate::fields::Replica::default()
            };
            txn.atomic(|| {
                // docs/spec/storage/migration.md, Abandoned
                txn.candidate_stale(txn.driver.generation())?;
                for table in schema.iter().flat_map(|schema| &schema.tables) {
                    txn.driver
                        .keys(&mut |keys| keys.documents_clear(&table.name, &identity_key))?;
                }
                let mut own = Vec::with_capacity(rooms.len());
                txn.driver.keys(&mut |keys| {
                    own.clear();
                    for (room, me) in rooms {
                        let author = (u64::from(me.account) << 32) | u64::from(me.device);
                        own.push((room, author, keys.room_own(&identity_key, room, author)?));
                    }
                    keys.identity_clear(&identity_key)?;
                    keys.origin_identity_clear(&identity_key)?;
                    for (room, author, kept) in &own {
                        keys.room_own_write(&identity_key, room, *author, kept)?;
                    }
                    Ok(())
                })?;
                txn.driver.outbox_clear(&identity_key)?;
                txn.holds_release_identity(&identity_key)?;
                txn.write_replica_for_identity(&identity_key, &replica)?;
                // docs/spec/sync/auth/partitions.yaml, Clear
                let mut items = crate::outbox::ItemRecord::new(&identity_key);
                let mut carried = false;
                for (room, author, kept) in &own {
                    for (turn, record) in kept {
                        items.framed((room.as_str(), *author, *turn), record);
                        carried = true;
                    }
                }
                if let Some(deferred) = deferred {
                    let queued = deferred.queued.clone();
                    txn.replica_defer(&identity_key, deferred)?;
                    for id in &queued {
                        let frames = txn.queued_frames(id)?;
                        if !frames.is_empty() {
                            items.pushed(id, &frames);
                            carried = true;
                        }
                    }
                    txn.laid_clear(&identity_key)?;
                } else {
                    txn.driver
                        .keys(&mut |keys| keys.field_replica_write(&identity_key, &numbered))?;
                    txn.commit_seq_high_delete()?;
                }
                if carried {
                    txn.driver.outbox_items(items)?;
                }
                let landing = txn.fields_landed_next()?;
                txn.fields_gone(landing)
            })?;
            *txn.store().replica_id.lock() = Some(replica_id);
            txn.store().partition_forget();
            if !kept {
                txn.store().reset_commit_seq_cache(0);
            }
            Ok(kept)
        })
    }
}

/// docs/spec/sync/auth/partitions.yaml, Principal
pub(in super::super) fn principal(txn: &Txn<'_>) -> Result<Option<String>, StorageError> {
    let Some(state) = state(txn)?.1 else {
        return Ok(None);
    };
    Ok(state.user.or_else(|| {
        (state.identity.as_ref())
            .and_then(|identity| identity.get("tokenIdentifier"))
            .and_then(value::Value::as_str)
            .map(str::to_owned)
    }))
}

pub(in super::super) fn state(
    txn: &Txn<'_>,
) -> Result<(String, Option<IdentityState>), StorageError> {
    let identity_key = txn.identity_key.read();
    if txn.store().layout()? != Layout::Bootstrapped {
        return Ok((identity_key.as_ref().to_owned(), None));
    }
    let state = txn
        .read_meta_for_identity(&txn.store().selector_key, IDENTITY_STATE_META)?
        .map(|state| {
            IdentityState::decode(&state)
                .map_err(|error| StorageError::corrupt("identity state", error.to_string()))
        })
        .transpose()?;
    match state {
        Some(state) if *state.identity_key == *identity_key => {
            Ok((identity_key.as_ref().to_owned(), Some(state)))
        }
        Some(_) => Err(StorageError::corrupt(
            "identity state",
            "names another partition than the active one".to_owned(),
        )),
        None => Ok((identity_key.as_ref().to_owned(), None)),
    }
}
