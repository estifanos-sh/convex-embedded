use super::documents::TableRuntime;
#[cfg(not(target_arch = "wasm32"))]
use super::owner_lease;
use super::{
    contract_matches_current_layout, sql, text_value, Arc, Clock, CommitResult, Driver,
    EmbeddedStore, FxHashMap, Guarded, Ordering, StorageError, StoreContract, StoreSchema,
    TableDef, TablePlacement, Txn, Value, Weak, COMMIT_SEQ_CACHE, IDENTITY_STATE_META,
    NEXT_STORE_INSTANCE, SCHEMA_MANIFEST_KEY, SCHEMA_SIGNATURE_KEY, STORE_META_IDENTITY,
};
use crate::keyspace::marks::Mark;

fn path_lock(path: &str) -> Arc<Guarded<()>> {
    let key = lock_key(path);
    let mut locks = super::PATH_LOCKS.lock();
    locks.retain(|_, lock| lock.strong_count() > 0);
    if let Some(existing) = locks.get(&key).and_then(Weak::upgrade) {
        return existing;
    }
    let new_lock = Arc::new(Guarded::new(()));
    locks.insert(key, Arc::downgrade(&new_lock));
    new_lock
}

#[cfg(not(target_arch = "wasm32"))]
fn lock_key(path: &str) -> String {
    use std::{fs, path::Path};
    let path = Path::new(path);
    if let Ok(canonical) = fs::canonicalize(path) {
        return canonical.to_string_lossy().into_owned();
    }
    if let (Some(parent), Some(file_name)) = (path.parent(), path.file_name()) {
        if let Ok(parent) = fs::canonicalize(parent) {
            return parent.join(file_name).to_string_lossy().into_owned();
        }
    }
    path.to_string_lossy().into_owned()
}

#[cfg(target_arch = "wasm32")]
fn lock_key(path: &str) -> String {
    path.to_owned()
}

pub(super) fn commit_seq_key(path_key: &str, identity_key: &str) -> String {
    format!("{path_key}\0{identity_key}")
}

impl EmbeddedStore {
    /// Opens the store on `identity_key`'s partition, then moves to the identity cached under
    /// `selector_key` when the store holds one.
    pub fn open(path: &str, selector_key: &str, identity_key: &str) -> Result<Self, StorageError> {
        Self::open_on(path, selector_key, identity_key, None)
    }

    pub(super) fn open_on(
        path: &str,
        selector_key: &str,
        identity_key: &str,
        io: Option<Arc<dyn crate::driver::Files>>,
    ) -> Result<Self, StorageError> {
        let path_key = lock_key(path);
        let operation_lock = path_lock(path);
        #[cfg(not(target_arch = "wasm32"))]
        let owner_lease = owner_lease(path, &path_key)?;
        let driver = {
            let _guard = operation_lock.lock();
            match io {
                Some(io) => Driver::open_on(path, io)?,
                None => Driver::open(path)?,
            }
        };
        let store = Self {
            instance: NEXT_STORE_INSTANCE.fetch_add(1, Ordering::Relaxed),
            open_id: *uuid::Uuid::new_v4().as_bytes(),
            driver,
            identity_key: Guarded::new(identity_key.to_owned()),
            selector_key: selector_key.to_owned(),
            commit_seq_key: Guarded::new(commit_seq_key(&path_key, identity_key)),
            path_key,
            operation_lock,
            #[cfg(not(target_arch = "wasm32"))]
            owner_lease: Guarded::new(owner_lease),
            tables: Guarded::new(FxHashMap::default()),
            clock: Guarded::new(Clock::new()),
            creation_time_pending: Guarded::new(0.0),
            commit_seq_pending: Guarded::new(0),
            replica_id: Guarded::new(None),
            absent_mutations: Guarded::new(FxHashMap::default()),
            remote_state_cache: Guarded::new(FxHashMap::default()),
            hydrated_field_cache: Guarded::new(crate::field::HydratedFieldCache::new(
                128,
                8 * 1024 * 1024,
            )),
            merge_writer_reserved: Guarded::new(FxHashMap::default()),
            merge_writer_staged: Guarded::new(Vec::new()),
            hydrated_field_staged: Guarded::new(Vec::new()),
            change_baseline_cache: Guarded::new(None),
            change_baseline_active: Guarded::new(FxHashMap::default()),
            candidate_seed_source: Guarded::new(None),
            wal_checkpoint_due: super::AtomicBool::new(false),
            closed: super::AtomicBool::new(false),
        };
        store.lock().validate_layout()?;
        let meta_table =
            sql::bootstrap::generation_identifier(sql::ledger::META, store.driver.generation());
        if store
            .read_tables()?
            .iter()
            .any(|table| table == &meta_table)
        {
            if let Some(state) =
                store.read(|txn| txn.read_meta_for_identity(selector_key, IDENTITY_STATE_META))?
            {
                let (identity_key, identity_json): (String, Option<String>) =
                    serde_json::from_str(&state).map_err(|error| {
                        StorageError::IncompatibleStore(format!(
                            "the cached identity state is corrupt: {error}"
                        ))
                    })?;
                store
                    .identity()
                    .write(&identity_key, identity_json.as_deref())?;
            }
        }
        Ok(store)
    }

    /// Close the store: every deferred commit is fenced and the shutdown checkpoint runs before
    /// this returns, and a failure of either is the error. Idempotent and terminal for the handle.
    /// An instance a failed durable sync ended closes without durable work and answers
    /// [`StorageError::Ended`] on this and every later close; either way the file lease is released,
    /// so the same path reopens without waiting for this handle to drop.
    pub fn close(&self) -> Result<(), StorageError> {
        let txn = self.lock();
        if self.closed.swap(true, Ordering::AcqRel) {
            return if txn.driver.ended() {
                Err(StorageError::Ended)
            } else {
                Ok(())
            };
        }
        let closed = txn.driver.close(!self.path_key.starts_with(":memory:"));
        #[cfg(not(target_arch = "wasm32"))]
        drop(self.owner_lease.lock().take());
        closed
    }

    pub fn setup(&self, schema: &StoreSchema) -> Result<(), StorageError> {
        StoreSchema::decode(schema)?;
        let current_signature = schema.hash.clone();
        let schema_manifest = serde_json::to_string(schema)
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        let txn = self.lock();
        let existing_tables = txn.store().read_tables()?;
        let has_bootstrap = existing_tables
            .iter()
            .any(|table| table == sql::bootstrap::BOOTSTRAP);
        if has_bootstrap {
            txn.driver.generation_write(txn.active_generation()?);
        }
        if existing_tables.is_empty() {
            txn.replace_store(
                schema,
                &current_signature,
                &schema_manifest,
                &existing_tables,
            )?;
            txn.activate_schema(schema)?;
            txn.replica_id()?;
            return Ok(());
        }
        if !has_bootstrap {
            return Err(StorageError::IncompatibleStore(
                "the store has no current bootstrap layout; the existing store was preserved"
                    .to_owned(),
            ));
        }
        let active = txn.active_contract()?;
        let requested = StoreContract::for_schema(schema);
        txn.leader_fence_read()?;
        let active_setup = txn.setup_hash_read(sql::bootstrap::ACTIVE_SETUP_HASH_KEY)?;
        let requested_setup = Self::target_setup_hash(&active_setup, schema);
        if !active.has_same_candidate_identity(&requested) || requested_setup != active_setup {
            return Err(StorageError::IncompatibleStore(
                "the store contract changed; use the device migration runner instead of direct setup"
                    .to_owned(),
            ));
        }
        txn.activate_schema(schema)?;
        txn.replica_id()?;
        Ok(())
    }

    pub(super) fn target_setup_hash(active_setup_hash: &str, schema: &StoreSchema) -> String {
        if schema.setup_hash.is_empty() {
            active_setup_hash.to_owned()
        } else {
            schema.setup_hash.clone()
        }
    }

    pub(super) fn read_tables(&self) -> Result<Vec<String>, StorageError> {
        let mut names = Vec::new();
        self.driver
            .run_rows(sql::bootstrap::LIST_TABLES, Vec::new(), |row| {
                names.push(row.text(0)?);
                Ok(())
            })?;
        Ok(names)
    }

    pub(super) fn creation_time_floor_key(&self) -> String {
        format!(
            "{}{}",
            sql::bootstrap::CREATION_TIME_FLOOR_PREFIX,
            self.identity_key.read()
        )
    }

    pub(super) fn observe_commit_seq(&self, commit_seq: i64) {
        let mut cache = COMMIT_SEQ_CACHE.lock();
        let entry = cache.entry(self.commit_seq_key.read()).or_insert(0);
        if commit_seq > *entry {
            *entry = commit_seq;
        }
    }

    pub(super) fn observe_commit_results(&self, commits: &[CommitResult]) {
        if let Some(max_seq) = commits.iter().map(|commit| commit.commit_seq).max() {
            self.observe_commit_seq(max_seq);
        }
    }

    pub(super) fn reset_commit_seq_cache(&self, max_seq: i64) {
        COMMIT_SEQ_CACHE
            .lock()
            .insert(self.commit_seq_key.read(), max_seq);
    }

    pub(super) fn def(&self, table: &str) -> Result<Arc<TableDef>, StorageError> {
        self.runtime(table).map(|table| table.def.clone())
    }

    pub(super) fn replicated_def(&self, table: &str) -> Result<Arc<TableDef>, StorageError> {
        let definition = self.def(table)?;
        if definition.placement != TablePlacement::Replicated {
            return Err(StorageError::Unsatisfiable(format!(
                "remote operation targets device table {table}"
            )));
        }
        Ok(definition)
    }

    pub(super) fn runtime(&self, table: &str) -> Result<Arc<TableRuntime>, StorageError> {
        self.tables
            .lock()
            .get(table)
            .cloned()
            .ok_or_else(|| StorageError::InvalidIdent(table.to_owned()))
    }
}

impl Txn<'_> {
    /// Refuses a store whose bootstrap layout is missing, corrupt, or not the current one, and
    /// activates its generation on the driver otherwise.
    fn validate_layout(&self) -> Result<(), StorageError> {
        let tables = self.store().read_tables()?;
        let has_bootstrap = tables
            .iter()
            .any(|table| table == sql::bootstrap::BOOTSTRAP);
        if tables.is_empty() {
            return Ok(());
        }
        if !has_bootstrap {
            return Err(StorageError::IncompatibleStore(
                "the store has no current bootstrap layout; the store was preserved".to_owned(),
            ));
        }
        self.active_contract()?;
        self.driver.generation_write(self.active_generation()?);
        Ok(())
    }

    /// The active contract, refused unless it names the current exact physical layout.
    pub(super) fn active_contract(&self) -> Result<StoreContract, StorageError> {
        let active = self
            .bootstrap_contract_read(sql::bootstrap::ACTIVE_CONTRACT_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "bootstrap has no active contract; the store was preserved".to_owned(),
                )
            })?;
        if !contract_matches_current_layout(&active) {
            return Err(StorageError::IncompatibleStore(
                "the active contract does not match the current exact physical layout; the store was preserved"
                    .to_owned(),
            ));
        }
        Ok(active)
    }

    pub(super) fn active_generation(&self) -> Result<i64, StorageError> {
        self.bootstrap_i64_read(sql::bootstrap::ACTIVE_GENERATION_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "bootstrap has no active generation; the store was preserved".to_owned(),
                )
            })
    }

    pub(super) fn stored_schema_manifest(&self) -> Result<Option<StoreSchema>, StorageError> {
        self.read_meta(SCHEMA_MANIFEST_KEY)?
            .map(|manifest| {
                #[cfg(feature = "testkit")]
                crate::types::MANIFEST_PARSES.with(|parses| parses.set(parses.get() + 1));
                serde_json::from_str(&manifest).map_err(|error| {
                    StorageError::IncompatibleStore(format!(
                        "the stored schema manifest is corrupt: {error}; the existing store was preserved"
                    ))
                })
            })
            .transpose()
    }

    pub(super) fn replace_store(
        &self,
        schema: &StoreSchema,
        schema_signature: &str,
        schema_manifest: &str,
        existing_tables: &[String],
    ) -> Result<(), StorageError> {
        let previous_generation = self.driver.generation();
        self.transaction_begin()?;
        let written = (|| -> Result<(), StorageError> {
            for table in existing_tables {
                self.driver
                    .execute(&sql::documents::drop_table(table), Vec::new())?;
            }
            self.driver.keys(|keys| {
                keys.documents_drop_all();
                Ok(())
            })?;
            self.driver
                .execute(sql::bootstrap::CREATE_BOOTSTRAP, Vec::new())?;
            self.driver
                .execute(sql::bootstrap::CREATE_ORIGIN, Vec::new())?;
            self.driver
                .execute(sql::bootstrap::CREATE_ORIGIN_PAYLOAD, Vec::new())?;
            self.write_bootstrap(sql::bootstrap::NEXT_GENERATION_KEY, b"2")?;
            self.driver.generation_write(1);
            self.create_system_schema()?;
            self.write_meta(SCHEMA_SIGNATURE_KEY, schema_signature)?;
            self.write_meta(SCHEMA_MANIFEST_KEY, schema_manifest)?;
            self.write_bootstrap(sql::bootstrap::ACTIVE_GENERATION_KEY, b"1")?;
            self.write_bootstrap(
                sql::bootstrap::ACTIVE_SETUP_HASH_KEY,
                schema.setup_hash.as_bytes(),
            )?;
            self.write_bootstrap(sql::bootstrap::LEADER_FENCE_KEY, b"0")?;
            let contract = serde_json::to_vec(&StoreContract::for_schema(schema))
                .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
            self.write_bootstrap(sql::bootstrap::ACTIVE_CONTRACT_KEY, &contract)?;
            Ok(())
        })();
        match written {
            Ok(()) => self.commit_transaction()?,
            Err(error) => {
                let rolled = self.rollback();
                self.driver.generation_write(previous_generation);
                return Err(error.with_rollback(rolled));
            }
        }
        *self.store().replica_id.lock() = None;
        self.store().reset_commit_seq_cache(0);
        self.store().remote_state_cache.lock().clear();
        self.driver.clear_statements();
        Ok(())
    }

    pub(super) fn write_bootstrap(&self, key: &str, value: &[u8]) -> Result<(), StorageError> {
        self.driver.execute(
            sql::bootstrap::WRITE_BOOTSTRAP,
            vec![text_value(key), Value::Blob(value.to_vec())],
        )
    }

    pub(super) fn leader_fence_read(&self) -> Result<i64, StorageError> {
        let bytes = self
            .bootstrap_read(sql::bootstrap::LEADER_FENCE_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "leader fence is missing; the store was preserved".to_owned(),
                )
            })?;
        let value = std::str::from_utf8(&bytes).map_err(|error| {
            StorageError::IncompatibleStore(format!(
                "leader fence is not UTF-8: {error}; the store was preserved"
            ))
        })?;
        let canonical = value == "0"
            || value
                .as_bytes()
                .first()
                .is_some_and(|first| first.is_ascii_digit() && *first != b'0')
                && value.as_bytes()[1..].iter().all(u8::is_ascii_digit);
        if !canonical {
            return Err(StorageError::IncompatibleStore(
                "leader fence is not a canonical nonnegative integer; the store was preserved"
                    .to_owned(),
            ));
        }
        value.parse::<i64>().map_err(|error| {
            StorageError::IncompatibleStore(format!(
                "leader fence is outside the signed integer range: {error}; the store was preserved"
            ))
        })
    }

    pub(super) fn bootstrap_read(&self, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        self.driver.run_row(
            sql::bootstrap::READ_BOOTSTRAP,
            vec![text_value(key)],
            |row| Ok(row.blob(0)?.to_vec()),
        )
    }

    pub(super) fn bootstrap_i64_read(&self, key: &str) -> Result<Option<i64>, StorageError> {
        self.bootstrap_read(key)?
            .map(|bytes| {
                std::str::from_utf8(&bytes)
                    .map_err(|error| {
                        StorageError::IncompatibleStore(format!(
                            "bootstrap {key} is not UTF-8: {error}"
                        ))
                    })?
                    .parse::<i64>()
                    .map_err(|error| {
                        StorageError::IncompatibleStore(format!(
                            "bootstrap {key} is not an integer: {error}"
                        ))
                    })
            })
            .transpose()
    }

    pub(super) fn bootstrap_contract_read(
        &self,
        key: &str,
    ) -> Result<Option<StoreContract>, StorageError> {
        self.bootstrap_read(key)?
            .map(|bytes| {
                serde_json::from_slice(&bytes).map_err(|error| {
                    StorageError::IncompatibleStore(format!(
                        "bootstrap {key} contract is corrupt: {error}"
                    ))
                })
            })
            .transpose()
    }

    pub(super) fn setup_hash_read(&self, key: &str) -> Result<String, StorageError> {
        if let Some(bytes) = self.bootstrap_read(key)? {
            return String::from_utf8(bytes).map_err(|error| {
                StorageError::IncompatibleStore(format!(
                    "bootstrap {key} setup identity is not UTF-8: {error}"
                ))
            });
        }
        Err(StorageError::IncompatibleStore(format!(
            "bootstrap {key} setup identity is missing; the store was preserved"
        )))
    }

    pub(super) fn commit_transaction(&self) -> Result<(), StorageError> {
        match self.transaction_commit() {
            Ok(()) => Ok(()),
            Err(error) => {
                let rolled = self.rollback();
                self.rolled_back();
                Err(error.with_rollback(rolled))
            }
        }
    }

    /// Run `write` inside one BEGIN/COMMIT. A nested call joins the enclosing transaction: its
    /// error propagates to the outer closure, which rolls the whole transaction back.
    pub(super) fn atomic<T>(
        &self,
        write: impl FnOnce() -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        if self.depth.get() > 0 {
            return write();
        }
        self.transaction_begin()?;
        self.depth.set(1);
        let written = write();
        self.depth.set(0);
        match written {
            Ok(value) => match self.transaction_commit() {
                Ok(()) => Ok(value),
                Err(error) => {
                    let rolled = self.rollback();
                    self.rolled_back();
                    Err(error.with_rollback(rolled))
                }
            },
            Err(error) => {
                let rolled = self.rollback();
                self.rolled_back();
                Err(error.with_rollback(rolled))
            }
        }
    }

    /// A failed WAL append may already have rolled the explicit transaction back inside the engine.
    pub(super) fn rollback(&self) -> Result<(), StorageError> {
        if self.driver.transaction_active() {
            self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new())
        } else {
            Ok(())
        }
    }

    /// Drop what a rolled-back transaction primed: the subscription state cache, and the fields
    /// it cached at versions that never became durable.
    pub(super) fn rolled_back(&self) {
        self.store().remote_state_cache.lock().clear();
        let staged = std::mem::take(&mut *self.store().hydrated_field_staged.lock());
        let mut cache = self.store().hydrated_field_cache.lock();
        for key in staged {
            cache.remove(&key);
        }
        let writers = std::mem::take(&mut *self.store().merge_writer_staged.lock());
        let mut reserved = self.store().merge_writer_reserved.lock();
        for (key, previous) in writers.into_iter().rev() {
            match previous {
                Some(state) => {
                    reserved.insert(key, state);
                }
                None => {
                    reserved.remove(&key);
                }
            }
        }
    }

    pub(super) fn create_system_schema(&self) -> Result<(), StorageError> {
        for statement in sql::bootstrap::generation_layout_manifest() {
            self.driver.execute(statement, Vec::new())?;
        }
        Ok(())
    }

    pub(super) fn reset_candidate_projection(
        &self,
        schema: &StoreSchema,
        generation: i64,
    ) -> Result<(), StorageError> {
        let prefix = format!("g{generation}__");
        let repository = sql::bootstrap::merge_repository_tables(generation);
        let replicas = sql::bootstrap::replica_table(generation);
        for table in self.store().read_tables()? {
            if table.starts_with(&prefix) && !repository.contains(&table) && table != replicas {
                self.driver
                    .execute(&sql::documents::drop_table(&table), Vec::new())?;
            }
        }
        // Once the setup ran, the candidate's device documents are the source's with the setup's
        // writes over them, and no other copy holds those writes: they are kept for
        // materialization to lay out again under the target.
        let setup_ran = self
            .bootstrap_read(sql::bootstrap::CANDIDATE_SETUP_STATE_KEY)?
            .as_deref()
            == Some(b"complete");
        let kept: Vec<&str> = if setup_ran {
            schema
                .tables
                .iter()
                .filter(|table| table.placement == TablePlacement::Device)
                .map(|table| table.name.as_str())
                .collect()
        } else {
            Vec::new()
        };
        self.driver
            .keys(|keys| keys.documents_drop_except(generation, &kept))?;
        self.create_system_schema()?;
        let manifest = serde_json::to_string(schema)
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        self.write_meta(SCHEMA_SIGNATURE_KEY, &schema.hash)?;
        self.write_meta(SCHEMA_MANIFEST_KEY, &manifest)?;
        self.write_bootstrap(sql::bootstrap::CANDIDATE_COPY_STATE_KEY, b"pending")?;
        self.driver.execute(
            sql::bootstrap::DELETE_BOOTSTRAP,
            vec![text_value(
                sql::bootstrap::CANDIDATE_COPY_CURSOR_KEY.to_owned(),
            )],
        )?;
        self.write_bootstrap(sql::bootstrap::CANDIDATE_MATERIALIZE_STATE_KEY, b"pending")?;
        self.driver.execute(
            sql::bootstrap::DELETE_BOOTSTRAP,
            vec![text_value(
                sql::bootstrap::CANDIDATE_MATERIALIZE_CURSOR_KEY.to_owned(),
            )],
        )
    }

    pub(super) fn activate_schema(&self, schema: &StoreSchema) -> Result<(), StorageError> {
        self.store().reset_commit_seq_cache(self.commit_seq_high()?);

        let tables = schema
            .tables
            .iter()
            .map(|table| {
                (
                    table.name.clone(),
                    Arc::new(TableRuntime::new(table.clone())),
                )
            })
            .collect();
        *self.store().tables.lock() = tables;
        let high = self.creation_time_high()?;
        self.store().clock.lock().observe(high);
        Ok(())
    }

    pub(super) fn read_meta(&self, key: &str) -> Result<Option<String>, StorageError> {
        self.read_meta_for_identity(STORE_META_IDENTITY, key)
    }

    pub(super) fn read_meta_for_identity(
        &self,
        identity_key: &str,
        key: &str,
    ) -> Result<Option<String>, StorageError> {
        self.driver.run_row(
            sql::ledger::READ_META,
            vec![text_value(identity_key), text_value(key)],
            |row| row.text(0),
        )
    }

    pub(super) fn write_meta(&self, key: &str, value: &str) -> Result<(), StorageError> {
        self.write_meta_for_identity(STORE_META_IDENTITY, key, value)
    }

    pub(super) fn write_meta_for_identity(
        &self,
        identity_key: &str,
        key: &str,
        value: &str,
    ) -> Result<(), StorageError> {
        self.driver.execute(
            sql::ledger::WRITE_META,
            vec![text_value(identity_key), text_value(key), text_value(value)],
        )
    }

    pub(super) fn creation_time_floor_read(&self) -> Result<Option<f64>, StorageError> {
        let key = self.store().creation_time_floor_key();
        self.bootstrap_read(&key)?
            .map(|bytes| {
                let text = std::str::from_utf8(&bytes).map_err(|error| {
                    StorageError::IncompatibleStore(format!(
                        "bootstrap {key} is not UTF-8: {error}"
                    ))
                })?;
                let value = text.parse::<f64>().map_err(|error| {
                    StorageError::IncompatibleStore(format!(
                        "bootstrap {key} is not a creation time: {error}"
                    ))
                })?;
                if value.is_finite() {
                    Ok(value)
                } else {
                    Err(StorageError::IncompatibleStore(format!(
                        "bootstrap {key} is not a finite creation time: {text}"
                    )))
                }
            })
            .transpose()
    }

    pub(super) fn creation_time_floor_raise(&self, value: f64) -> Result<(), StorageError> {
        if !value.is_finite() || value <= 0.0 {
            return Ok(());
        }
        let stored = self.creation_time_floor_read()?.unwrap_or(0.0);
        if value <= stored {
            return Ok(());
        }
        self.write_bootstrap(
            &self.store().creation_time_floor_key(),
            value.to_string().as_bytes(),
        )
    }

    pub(super) fn creation_time_note(&self, value: f64) {
        if !value.is_finite() {
            return;
        }
        let mut pending = self.store().creation_time_pending.lock();
        if value > *pending {
            *pending = value;
        }
    }

    pub(super) fn creation_time_high(&self) -> Result<f64, StorageError> {
        if let Some(floor) = self.creation_time_floor_read()? {
            return Ok(floor);
        }
        let scanned = self.max_creation_time()?;
        self.creation_time_floor_raise(scanned)?;
        Ok(scanned)
    }

    pub(super) fn commit_seq_high_read(&self) -> Result<Option<i64>, StorageError> {
        let identity = self.store().identity_key.read();
        self.driver
            .keys(|keys| keys.mark_read(Mark::CommitSeq, &identity))?
            .map(|high| {
                i64::try_from(high).map_err(|_| {
                    StorageError::IncompatibleStore(format!(
                        "the commit-sequence mark {high} is past an i64"
                    ))
                })
            })
            .transpose()
    }

    pub(super) fn commit_seq_high_raise(&self, value: i64) -> Result<(), StorageError> {
        let Ok(value) = u64::try_from(value) else {
            return Ok(());
        };
        if value == 0 {
            return Ok(());
        }
        let identity = self.store().identity_key.read();
        self.driver.keys(|keys| {
            if keys.mark_read(Mark::CommitSeq, &identity)?.unwrap_or(0) < value {
                keys.mark_write(Mark::CommitSeq, &identity, value);
            }
            Ok(())
        })
    }

    pub(super) fn commit_seq_high_delete(&self) -> Result<(), StorageError> {
        let identity = self.store().identity_key.read();
        self.driver.keys(|keys| {
            keys.mark_delete(Mark::CommitSeq, &identity);
            Ok(())
        })
    }

    pub(super) fn commit_seq_note(&self, value: i64) {
        let mut pending = self.store().commit_seq_pending.lock();
        if value > *pending {
            *pending = value;
        }
    }

    pub(super) fn commit_seq_high(&self) -> Result<i64, StorageError> {
        if let Some(high) = self.commit_seq_high_read()? {
            return Ok(high);
        }
        let scanned = self.max_commit_seq()?;
        self.commit_seq_high_raise(scanned)?;
        Ok(scanned)
    }

    pub(super) fn max_commit_seq(&self) -> Result<i64, StorageError> {
        Ok(self
            .driver
            .run_row(
                sql::ledger::MAX_COMMIT_SEQ,
                vec![text_value(self.identity_key.read()); 4],
                |row| row.int(0),
            )?
            .unwrap_or(0))
    }

    pub(super) fn transaction_begin(&self) -> Result<(), StorageError> {
        *self.store().creation_time_pending.lock() = 0.0;
        *self.store().commit_seq_pending.lock() = 0;
        self.driver
            .execute(sql::bootstrap::BEGIN_TRANSACTION, Vec::new())
    }

    pub(super) fn transaction_commit(&self) -> Result<(), StorageError> {
        let creation_time = *self.store().creation_time_pending.lock();
        self.creation_time_floor_raise(creation_time)?;
        let commit_seq = *self.store().commit_seq_pending.lock();
        self.commit_seq_high_raise(commit_seq)?;
        self.driver.execute(sql::bootstrap::COMMIT, Vec::new())?;
        self.store().hydrated_field_staged.lock().clear();
        self.store().merge_writer_staged.lock().clear();
        Ok(())
    }

    /// Cache a field the transaction in flight extended, at the version it is writing. The rest
    /// of the transaction reads it from the cache; a rollback removes it again.
    pub(super) fn hydrated_field_stage(
        &self,
        manifest: &crate::types::MergeFieldManifest,
        doc: crate::field::MergeField,
        bytes: usize,
    ) -> Result<(), StorageError> {
        // The projection is written in the same transaction as the manifest it describes, so a
        // rollback drops both.
        self.merge_projection_write(manifest, &doc)?;
        let key = super::merge_hydrated_field_key(manifest);
        self.store().hydrated_field_staged.lock().push(key.clone());
        self.store()
            .hydrated_field_cache
            .lock()
            .insert(key, doc, bytes);
        Ok(())
    }

    pub(super) fn max_creation_time(&self) -> Result<f64, StorageError> {
        let tables: Vec<Arc<TableRuntime>> = self.store().tables.lock().values().cloned().collect();
        let mut max = 0.0_f64;
        for table in tables {
            #[expect(
                clippy::redundant_closure_for_method_calls,
                reason = "the method's receiver lifetimes are not general enough for a path"
            )]
            let high = self.documents(&table, |documents| documents.watermark())?;
            if let Some(high) = high {
                max = max.max(high);
            }
        }
        Ok(max)
    }

    pub(super) fn wal_checkpoint_due(&self) -> Result<bool, StorageError> {
        let due = self.driver.wal_frames()? >= crate::WAL_CHECKPOINT_FRAMES;
        self.store()
            .wal_checkpoint_due
            .store(due, Ordering::Release);
        Ok(due)
    }

    pub(super) fn reserve_commit_seq(&self) -> Result<i64, StorageError> {
        let key = self.store().commit_seq_key.read();
        let next = if let Some(max_seq) = COMMIT_SEQ_CACHE.lock().get_mut(&key) {
            *max_seq += 1;
            *max_seq
        } else {
            let next = self.commit_seq_high()? + 1;
            COMMIT_SEQ_CACHE.lock().insert(key, next);
            next
        };
        self.commit_seq_note(next);
        Ok(next)
    }
}
