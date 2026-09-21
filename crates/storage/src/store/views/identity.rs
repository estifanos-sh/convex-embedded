use super::Scope;
use crate::store::{
    commit_seq_key, lock, sql, Clock, OriginKind, StorageError, IDENTITY_STATE_META,
};

#[derive(Clone, Copy)]
pub struct Identity<'a> {
    pub(super) scope: Scope<'a>,
}

impl Identity<'_> {
    pub fn read(&self) -> Result<(String, Option<String>), StorageError> {
        self.scope.run(|txn| {
            let identity_key = txn.identity_key.read();
            let state = txn
                .read_meta_for_identity(&txn.store().selector_key, IDENTITY_STATE_META)?
                .map(|state| {
                    serde_json::from_str::<(String, Option<String>)>(&state).map_err(|error| {
                        StorageError::IncompatibleStore(format!(
                            "the cached identity state is corrupt: {error}"
                        ))
                    })
                })
                .transpose()?;
            let identity_json = match state {
                Some((stored_key, identity)) if stored_key == identity_key => identity,
                Some(_) => {
                    return Err(StorageError::IncompatibleStore(
                        "the cached identity key does not match the active partition".to_owned(),
                    ));
                }
                None => None,
            };
            Ok((identity_key, identity_json))
        })
    }

    pub fn write(
        &self,
        identity_key: &str,
        identity_json: Option<&str>,
    ) -> Result<(), StorageError> {
        self.scope.run(|txn| {
            let state = serde_json::to_string(&(identity_key, identity_json))
                .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
            let has_origin = txn
                .store()
                .read_tables()?
                .iter()
                .any(|table| table == sql::bootstrap::ORIGIN);
            let replica_id = txn.atomic(|| {
                txn.write_meta_for_identity(
                    &txn.store().selector_key,
                    IDENTITY_STATE_META,
                    &state,
                )?;
                if has_origin {
                    txn.origin_write_for_identity(
                        identity_key,
                        OriginKind::Identity,
                        txn.store().selector_key.as_bytes(),
                        state.as_bytes(),
                    )?;
                    return txn.ensure_replica_for_identity(identity_key).map(Some);
                }
                Ok(None)
            })?;
            if txn.identity_key.read() == identity_key {
                if let Some(replica_id) = replica_id {
                    *lock(&txn.store().replica_id) = Some(replica_id);
                }
                return Ok(());
            }
            txn.identity_key.write(identity_key.to_owned());
            txn.store()
                .commit_seq_key
                .write(commit_seq_key(&txn.store().path_key, identity_key));
            *lock(&txn.store().replica_id) = replica_id;
            lock(&txn.store().absent_mutations).clear();
            *lock(&txn.store().clock) = Clock::new();
            txn.store().reset_commit_seq_cache(txn.commit_seq_high()?);
            let high = txn.creation_time_high()?;
            lock(&txn.store().clock).observe(high);
            Ok(())
        })
    }
}
