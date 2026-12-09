use super::scoped;
use crate::keyspace::bootstrap::Layout;
use crate::keyspace::replicas::ReplicaRecord;
use crate::store::{Clock, IDENTITY_STATE_META, StorageError, Txn};
use crate::types::IdentityState;

scoped! { Identity }

impl Identity<'_> {
    /// The active partition's key: what every partition-scoped read and write addresses.
    #[must_use]
    pub fn key(&self) -> String {
        self.store.identity_key.read().as_ref().to_owned()
    }

    /// Whether the active partition's key is `key`, read without a copy.
    #[must_use]
    pub fn named(&self, key: &str) -> bool {
        self.store.identity_key.read().as_ref() == key
    }

    pub fn read(&self) -> Result<(String, Option<value::Value>), StorageError> {
        let (identity_key, state) = self.state()?;
        Ok((identity_key, state.and_then(|state| state.identity)))
    }

    /// The user the active partition's Convex Auth session belongs to, as the deployment last
    /// answered it: what the device answers its own session's `getSession` with
    /// (docs/spec/sync/auth/partitions.yaml, Principal).
    pub fn user(&self) -> Result<Option<String>, StorageError> {
        Ok(self.state()?.1.and_then(|state| state.user))
    }

    fn state(&self) -> Result<(String, Option<IdentityState>), StorageError> {
        self.store.read(|txn| {
            let identity_key = txn.identity_key.read();
            if txn.store().layout()? != Layout::Bootstrapped {
                return Ok((identity_key.as_ref().to_owned(), None));
            }
            let state = txn
                .read_meta_for_identity(&txn.store().selector_key, IDENTITY_STATE_META)?
                .map(|state| {
                    IdentityState::decode(&state).map_err(|error| {
                        StorageError::IncompatibleStore(format!(
                            "the cached identity state is corrupt: {error}"
                        ))
                    })
                })
                .transpose()?;
            match state {
                Some(state) if *state.identity_key == *identity_key => {
                    Ok((identity_key.as_ref().to_owned(), Some(state)))
                }
                Some(_) => Err(StorageError::IncompatibleStore(
                    "the cached identity key does not match the active partition".to_owned(),
                )),
                None => Ok((identity_key.as_ref().to_owned(), None)),
            }
        })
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
            // The state the store already holds, as an open finds it, is not written again.
            let held = txn
                .read_meta_for_identity(&txn.store().selector_key, IDENTITY_STATE_META)?
                .is_some_and(|held| held == state);
            let open = txn.store().replica_id.lock().is_none()
                || *txn.identity_key.read() != *identity_key;
            let replica_id = txn.atomic(|| {
                if !held {
                    txn.write_meta_for_identity(
                        &txn.store().selector_key,
                        IDENTITY_STATE_META,
                        &state,
                    )?;
                }
                if bootstrapped {
                    return txn
                        .ensure_replica_for_identity(identity_key, open)
                        .map(|replica| Some(replica.id));
                }
                Ok(None)
            })?;
            if *txn.identity_key.read() == *identity_key {
                if let Some(replica_id) = replica_id {
                    *txn.store().replica_id.lock() = Some(replica_id);
                }
                return Ok(());
            }
            txn.identity_key.write(identity_key.into());
            *txn.store().replica_id.lock() = replica_id;
            txn.store().partition_forget();
            let mut clock = txn.store().clock.lock();
            *clock = Clock::new(clock.reading);
            drop(clock);
            txn.store().reset_commit_seq_cache(txn.commit_seq_high()?);
            let high = txn.creation_time_high()?;
            Txn::seed(&mut txn.store().clock.lock(), high);
            Ok(())
        })
    }

    /// Deletes everything under the active identity partition and mints it a new replica, but
    /// for its unsent writes, which its outbox keeps for a carry to replay.
    /// docs/spec/storage/outbox.md, Stale. A partition whose queue holds pushes keeps the queue
    /// and its replica instead, which takes a new one once they are answered
    /// (docs/spec/sync/auth/partitions.yaml, Clear). Each room of `rooms` keeps the frame records
    /// of the device's room author there, read from the store in the clear's commit, so its chain
    /// resumes past its last and a queued push's frame is still held (docs/spec/sync/peers.yaml,
    /// Forked).
    pub fn clear(&self, rooms: &[(String, sequence::room::Author)]) -> Result<(), StorageError> {
        self.store.read(|txn| {
            let identity_key = txn.identity_key.read();
            if txn.bootstrap_i64_read(crate::keyspace::bootstrap::ACTIVE_GENERATION_KEY)?
                != Some(txn.driver.generation())
            {
                return Err(StorageError::Unsatisfiable(
                    "cannot clear while a candidate generation is bound".to_owned(),
                ));
            }
            txn.driver.fence(false)?;
            let left = txn.read_replica_for_identity(&identity_key)?;
            let deferred = txn.replica_deferred(&identity_key)?;
            let replica = match (left, &deferred) {
                (Some(left), Some(_)) => left,
                (left, _) => {
                    let id = txn.store().entropy.lock().uuid();
                    // The partition keeps its root, so the prefixes its runtime mints under stay
                    // its own.
                    ReplicaRecord::new(id, left.map_or(id, |left| left.root))
                }
            };
            let kept = deferred.is_some();
            let replica_id = replica.id;
            let mut numbered = txn
                .driver
                .keys(&mut |keys| keys.field_replica_read(&identity_key))?;
            numbered.redraw();
            // docs/spec/sync/peers.yaml, Stamp: the directory keeps the author's index across a
            // clear, so its fresh writer frames under a draw no frame of it went under before.
            let numbered = crate::fields::Replica {
                base: numbered.base,
                draw: numbered.draw,
                drawn: numbered.drawn,
                ..crate::fields::Replica::default()
            };
            txn.atomic(|| {
                let tables: Vec<_> = txn.store().tables.lock().defs().collect();
                for table in tables {
                    txn.driver
                        .keys(&mut |keys| keys.documents_clear(&table.name, &identity_key))?;
                }
                txn.driver.keys(&mut |keys| {
                    let mut own = Vec::with_capacity(rooms.len());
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
                txn.holds_release_identity(&identity_key)?;
                txn.write_replica_for_identity(&identity_key, &replica)?;
                if let Some(deferred) = deferred {
                    return txn.replica_defer(&identity_key, deferred);
                }
                txn.driver
                    .keys(&mut |keys| keys.field_replica_write(&identity_key, &numbered))?;
                txn.commit_seq_high_delete()
            })?;
            *txn.store().replica_id.lock() = Some(replica_id);
            txn.store().partition_forget();
            if !kept {
                txn.store().reset_commit_seq_cache(0);
            }
            Ok(())
        })
    }
}
