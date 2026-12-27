use sequence::room::Author;

use crate::keyspace::Keys;
use crate::keyspace::bootstrap::{ACTIVE_GENERATION_KEY, Layout};
use crate::keyspace::replicas::ReplicaRecord;
use crate::outbox::ItemRecord;
use crate::store::receivers::{Identity, Stepped};
use crate::store::{Clock, IDENTITY_STATE_META, StorageError, Txn};
use crate::types::IdentityState;

impl<At> Identity<'_, At> {
    #[must_use]
    pub fn key(&self) -> String {
        String::from(&self.store.identity_key)
    }

    #[must_use]
    pub fn named(&self, key: &str) -> bool {
        self.store.identity_key.read().as_ref() == key
    }

    /// docs/spec/sync/hosted.yaml, Unwritten
    #[must_use]
    pub fn session(&self) -> ([u8; 16], u32) {
        self.store.session.read()
    }

    pub fn advance(&self, next: u32) {
        let mut session = self.store.session.lock();
        session.1 = session.1.max(next);
    }

    pub fn follow(&self, session: ([u8; 16], u32)) {
        self.store.session.write(session);
    }
}

impl Identity<'_, Stepped> {
    pub fn read(&self) -> Result<(String, Option<value::Value>), StorageError> {
        let (key, state) = self.store.read(state)?;
        Ok((key, state.and_then(|state| state.identity)))
    }

    /// docs/spec/sync/auth/partitions.yaml, Principal
    pub fn user(&self) -> Result<Option<String>, StorageError> {
        Ok(self.store.read(state)?.1.and_then(|state| state.user))
    }

    /// docs/spec/sync/auth/partitions.yaml, Principal
    pub fn principal(&self) -> Result<Option<String>, StorageError> {
        self.store.read(principal)
    }

    pub fn write(
        &self,
        identity_key: &str,
        identity: Option<&value::Value>,
        user: Option<&str>,
    ) -> Result<(), StorageError> {
        let next = IdentityState {
            identity_key: identity_key.to_owned(),
            identity: identity.cloned(),
            user: user.map(str::to_owned),
        }
        .encode();
        self.store.read(|txn| {
            let bootstrapped = txn.store().layout()? == Layout::Bootstrapped;
            let switched = *txn.identity_key.read() != *identity_key;
            let unopened = switched || txn.store().replica_id.lock().is_none();
            let (replica, highs) = txn.atomic(|| {
                txn.identity_keep(&next)?;
                let replica = (bootstrapped && unopened)
                    .then(|| txn.open_replica_for_identity(identity_key))
                    .transpose()?;
                let highs = switched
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
                return Ok(());
            };
            txn.identity_key.write(identity_key.into());
            txn.store().replica_id.write(replica);
            txn.store().partition_forget();
            txn.store().reset_commit_seq_cache(seq);
            let mut clock = txn.store().clock.lock();
            *clock = Clock::new(clock.reading);
            Txn::seed(&mut clock, high);
            Ok(())
        })
    }

    /// docs/spec/storage/outbox.md, Stale; docs/spec/sync/auth/partitions.yaml, Clear;
    /// docs/spec/sync/peers.yaml, Forked
    pub fn clear(&self, rooms: &[(String, Author)]) -> Result<(), StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            if txn.bootstrap_i64_read(ACTIVE_GENERATION_KEY)? != Some(txn.driver.generation()) {
                return Err(candidate_bound());
            }
            let schema = txn.stored_schema_manifest()?;
            txn.driver.fence(false)?;
            let left = txn.read_replica_for_identity(&identity)?;
            let id = txn.store().entropy.lock().uuid();
            let record = ReplicaRecord::new(id, left.map_or(id, |left| left.root));
            let mut drawn = txn
                .driver
                .keys(&mut |keys| keys.field_replica_read(&identity))?;
            drawn.redraw();
            // docs/spec/sync/peers.yaml, Stamp
            let numbered = crate::fields::Replica {
                base: drawn.base,
                draw: drawn.draw,
                drawn: drawn.drawn,
                landed: drawn.landed,
                ..crate::fields::Replica::default()
            };
            txn.atomic(|| {
                // docs/spec/storage/migration.md, Abandoned
                txn.candidate_stale(txn.driver.generation())?;
                for table in schema.iter().flat_map(|schema| &schema.tables) {
                    txn.driver
                        .keys(&mut |keys| keys.documents_clear(&table.name, &identity))?;
                }
                let (items, carried) = txn
                    .driver
                    .keys(&mut |keys| cleared_but_own(keys, &identity, rooms))?;
                txn.driver.outbox_clear(&identity)?;
                txn.holds_release_identity(&identity)?;
                txn.write_replica_for_identity(&identity, &record)?;
                txn.driver
                    .keys(&mut |keys| keys.field_replica_write(&identity, &numbered))?;
                txn.commit_seq_high_delete()?;
                if carried {
                    txn.driver.outbox_items(items)?;
                }
                let landing = txn.fields_landed_next()?;
                txn.fields_gone(landing)
            })?;
            txn.store().replica_id.write(Some(record.replica()));
            txn.store().partition_forget();
            txn.store().reset_commit_seq_cache(0);
            Ok(())
        })
    }
}

impl Txn<'_> {
    fn identity_keep(&self, state: &[u8]) -> Result<(), StorageError> {
        let selector = &self.store().selector_key;
        let held = self.read_meta_for_identity(selector, IDENTITY_STATE_META)?;
        if held.as_deref() != Some(state) {
            self.write_meta_for_identity(selector, IDENTITY_STATE_META, state)?;
        }
        Ok(())
    }
}

/// docs/spec/sync/auth/partitions.yaml, Clear; docs/spec/sync/peers.yaml, Forked
fn cleared_but_own(
    keys: &mut Keys<'_>,
    identity: &str,
    rooms: &[(String, Author)],
) -> Result<(ItemRecord, bool), StorageError> {
    let own = rooms
        .iter()
        .map(|(room, me)| {
            let author = (u64::from(me.account) << 32) | u64::from(me.device);
            Ok((room, author, keys.room_own(identity, room, author)?))
        })
        .collect::<Result<Vec<_>, StorageError>>()?;
    keys.identity_clear(identity)?;
    keys.origin_identity_clear(identity)?;
    let mut items = ItemRecord::new(identity);
    let mut carried = false;
    for (room, author, kept) in &own {
        keys.room_own_write(identity, room, *author, kept)?;
        for (turn, record) in kept {
            items.framed((room.as_str(), *author, *turn), record);
            carried = true;
        }
    }
    Ok((items, carried))
}

/// docs/spec/sync/auth/partitions.yaml, Principal
pub(in super::super) fn principal(txn: &Txn<'_>) -> Result<Option<String>, StorageError> {
    Ok(state(txn)?.1.and_then(|state| {
        state.user.or_else(|| {
            let claim = state.identity?;
            claim.get("tokenIdentifier")?.as_str().map(str::to_owned)
        })
    }))
}

pub(in super::super) fn state(
    txn: &Txn<'_>,
) -> Result<(String, Option<IdentityState>), StorageError> {
    let identity = txn.identity_key.read();
    let key = identity.as_ref().to_owned();
    if txn.store().layout()? != Layout::Bootstrapped {
        return Ok((key, None));
    }
    let state = txn
        .read_meta_for_identity(&txn.store().selector_key, IDENTITY_STATE_META)?
        .map(|bytes| {
            IdentityState::decode(&bytes).map_err(|error| corrupt_state(error.to_string()))
        })
        .transpose()?;
    if state
        .as_ref()
        .is_some_and(|state| state.identity_key != key)
    {
        return Err(corrupt_state(
            "names another partition than the active one".to_owned(),
        ));
    }
    Ok((key, state))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn candidate_bound() -> StorageError {
    StorageError::Unsatisfiable("cannot clear while a candidate generation is bound".to_owned())
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn corrupt_state(what: String) -> StorageError {
    StorageError::corrupt("identity state", what)
}
