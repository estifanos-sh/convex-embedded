use crate::keyspace::bootstrap::Layout;
use super::scoped;
use crate::store::{
    commit_seq_key, sql, text_value, Clock, OriginKind, StorageError, IDENTITY_STATE_META,
};

scoped! { Identity }

impl Identity<'_> {
    pub fn read(&self) -> Result<(String, Option<String>), StorageError> {
        self.store.read(|txn| {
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
        self.store.read(|txn| {
            let state = serde_json::to_string(&(identity_key, identity_json))
                .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
            let has_origin = txn.store().layout()? == Layout::Bootstrapped;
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
                    *txn.store().replica_id.lock() = Some(replica_id);
                }
                return Ok(());
            }
            txn.identity_key.write(identity_key.to_owned());
            txn.store()
                .commit_seq_key
                .write(commit_seq_key(&txn.store().path_key, identity_key));
            *txn.store().replica_id.lock() = replica_id;
            txn.store().absent_mutations.lock().clear();
            *txn.store().clock.lock() = Clock::new();
            txn.store().reset_commit_seq_cache(txn.commit_seq_high()?);
            let high = txn.creation_time_high()?;
            txn.store().clock.lock().observe(high);
            Ok(())
        })
    }

    /// Deletes everything under the active identity partition and mints it a new replica.
    pub fn clear(&self) -> Result<(), StorageError> {
        self.store.read(|txn| {
            let identity_key = txn.identity_key.read();
            if txn.bootstrap_i64_read(sql::bootstrap::ACTIVE_GENERATION_KEY)?
                != Some(txn.driver.generation())
            {
                return Err(StorageError::Unsatisfiable(
                    "cannot clear while a candidate generation is bound".to_owned(),
                ));
            }
            let replica_id = crate::store::writer::replica_id_create()?;
            txn.driver
                .execute(sql::bootstrap::CREATE_ORIGIN_PAYLOAD_REACHABLE, Vec::new())?;
            txn.atomic(|| {
                let tables: Vec<_> = txn.store().tables.lock().values().cloned().collect();
                for table in tables {
                    #[expect(
                        clippy::redundant_closure_for_method_calls,
                        reason = "the method's receiver lifetimes are not general enough for a path"
                    )]
                    txn.documents(&table, |documents| documents.clear())?;
                }
                for sql in [
                    sql::bootstrap::CLEAR_ORIGIN,
                    sql::ledger::CLEAR_COMMITS,
                    sql::ledger::CLEAR_MUTATIONS,
                    sql::ledger::CLEAR_BLOBS,
                    sql::revisions::CLEAR_REVS,
                    sql::revisions::CLEAR_DIRTY_HEADS,
                    sql::merge_state::CLEAR_MANIFEST,
                    sql::merge_state::CLEAR_CHANGE_VERSIONS,
                    sql::merge_state::CLEAR_EFFECTS,
                    sql::merge_state::CLEAR_CHECKPOINT,
                    sql::merge_state::CLEAR_LOCAL_FIELDS,
                    sql::projections::CLEAR_PROJECTIONS,
                    sql::projections::CLEAR_MEMBERSHIPS,
                    sql::projections::CLEAR_RESULTS,
                    sql::replication::CLEAR_REPLICAS,
                    sql::assets::CLEAR_FILES,
                    sql::replication::CLEAR_ID_MAPPINGS,
                    sql::assets::CLEAR_UPLOADS,
                    sql::replication::CLEAR_REMOTE,
                    sql::replication::CLEAR_REMOTE_PAGE_RECEIPTS,
                    sql::replication::CLEAR_REMOTE_PAGE_ATTEMPTS,
                    sql::schedules::CLEAR_SCHEDULES,
                ] {
                    txn.driver
                        .execute(sql, vec![text_value(txn.identity_key)])?;
                }
                txn.driver.keys(|keys| {
                    keys.identity_clear(&identity_key);
                    Ok(())
                })?;
                txn.membership_cache_clear();
                txn.origin_payload_orphan_delete()?;
                txn.commit_seq_high_delete()?;
                txn.write_replica_for_identity(&identity_key, replica_id)?;
                Ok(())
            })?;
            *txn.store().replica_id.lock() = Some(replica_id);
            txn.store().change_baseline_active.lock().clear();
            txn.store().reset_commit_seq_cache(0);
            Ok(())
        })
    }
}
