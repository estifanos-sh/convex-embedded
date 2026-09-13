use super::documents::TableRuntime;
#[cfg(not(target_arch = "wasm32"))]
use super::owner_lease;
use super::{
    blob_at, bootstrap_i64_read, combine_rollback, commit_seq_key, contract_matches_current_layout,
    create_replica_id, expected_doc_indexes, int_at, is_built_in_index, is_valid_ident, lock,
    lock_key, max_commit_seq_params, path_lock, physical_index_columns, real_at,
    require_doc_base_columns, sql, text_at, text_ref_at, text_value, validate_store_schema,
    wall_ms, Arc, Clock, CommitResult, EmbeddedStore, FxHashMap, FxHashSet, Instant, Mutex,
    Ordering, OriginKind, ReadPlan, StorageError, StoreContract, StoreSchema, TableDef,
    TablePlacement, TursoDriver, Value, COMMIT_SEQ_CACHE, IDENTITY_STATE_META, NEXT_STORE_INSTANCE,
    SCHEMA_MANIFEST_KEY, SCHEMA_SIGNATURE_KEY, STORE_META_IDENTITY,
};

pub(super) struct MutableKey(Mutex<String>);

impl MutableKey {
    pub(super) fn new(value: String) -> Self {
        Self(Mutex::new(value))
    }

    pub(super) fn clone(&self) -> String {
        lock(&self.0).clone()
    }

    pub(super) fn write(&self, value: String) {
        *lock(&self.0) = value;
    }
}

impl EmbeddedStore {
    pub fn open(path: &str) -> Result<Self, StorageError> {
        Self::open_with_identity_key(path, "")
    }

    #[allow(
        clippy::too_many_lines,
        reason = "opening validates the physical layout before exposing the store"
    )]
    pub fn open_with_identity_key(path: &str, identity_key: &str) -> Result<Self, StorageError> {
        let path_key = lock_key(path);
        let operation_lock = path_lock(path);
        #[cfg(not(target_arch = "wasm32"))]
        let owner_lease = owner_lease(path, &path_key)?;
        let driver = {
            let _guard = lock(&operation_lock);
            TursoDriver::open(path)?
        };
        let mut has_tables = false;
        let mut has_bootstrap = false;
        driver.run_rows(sql::bootstrap::LIST_TABLES, Vec::new(), |row| {
            has_tables = true;
            if text_ref_at(row, 0)? == sql::bootstrap::BOOTSTRAP {
                has_bootstrap = true;
            }
            Ok(())
        })?;
        if has_tables && !has_bootstrap {
            return Err(StorageError::IncompatibleStore(
                "the store has no current bootstrap layout; the store was preserved".to_owned(),
            ));
        }
        if has_bootstrap {
            let active_contract = driver
                .run_row(
                    sql::bootstrap::READ_BOOTSTRAP,
                    vec![text_value(sql::bootstrap::ACTIVE_CONTRACT_KEY.to_owned())],
                    |row| {
                        let bytes = blob_at(row, 0)?;
                        serde_json::from_slice::<StoreContract>(&bytes).map_err(|error| {
                            StorageError::IncompatibleStore(format!(
                                "bootstrap active contract is corrupt: {error}; the store was preserved"
                            ))
                        })
                    },
                )?
                .ok_or_else(|| {
                    StorageError::IncompatibleStore(
                        "bootstrap has no active contract; the store was preserved".to_owned(),
                    )
                })?;
            if !contract_matches_current_layout(&active_contract) {
                return Err(StorageError::IncompatibleStore(
                    "the active contract does not match the current exact physical layout; the store was preserved"
                        .to_owned(),
                ));
            }
            let generation = bootstrap_i64_read(&driver, sql::bootstrap::ACTIVE_GENERATION_KEY)?
                .ok_or_else(|| {
                    StorageError::IncompatibleStore(
                        "bootstrap has no active generation; the store was preserved".to_owned(),
                    )
                })?;
            driver.generation_write(generation);
        }
        Ok(Self {
            instance: NEXT_STORE_INSTANCE.fetch_add(1, Ordering::Relaxed),
            driver,
            identity_key: MutableKey::new(identity_key.to_owned()),
            selector_key: identity_key.to_owned(),
            commit_seq_key: MutableKey::new(commit_seq_key(&path_key, identity_key)),
            path_key,
            operation_lock,
            #[cfg(not(target_arch = "wasm32"))]
            _owner_lease: owner_lease,
            tables: Mutex::new(FxHashMap::default()),
            plans: Mutex::new(FxHashMap::default()),
            clock: Mutex::new(Clock::new()),
            creation_time_pending: Mutex::new(0.0),
            commit_seq_pending: Mutex::new(0),
            replica_id: Mutex::new(None),
            absent_mutations: Mutex::new(FxHashMap::default()),
            remote_state_cache: Mutex::new(FxHashMap::default()),
            hydrated_field_cache: Mutex::new(crate::crdt::HydratedFieldCache::new(
                128,
                8 * 1024 * 1024,
            )),
            candidate_seed_source: Mutex::new(None),
        })
    }

    pub fn open_with_cached_identity_key(
        path: &str,
        selector_key: &str,
        default_identity_key: &str,
    ) -> Result<Self, StorageError> {
        let opened = Instant::now();
        let mut store = Self::open_with_identity_key(path, default_identity_key)?;
        selector_key.clone_into(&mut store.selector_key);
        let listed = Instant::now();
        let tables = store.read_tables()?;
        crate::log_open_phase("read_tables", listed);
        let cached = Instant::now();
        let meta_table = sql::bootstrap::generation_identifier(
            sql::ledger::META_TABLE,
            store.driver.generation(),
        );
        if tables.iter().any(|table| table == &meta_table) {
            if let Some(state) =
                store.read_meta_for_identity_unlocked(selector_key, IDENTITY_STATE_META)?
            {
                let (identity_key, identity_json): (String, Option<String>) =
                    serde_json::from_str(&state).map_err(|error| {
                        StorageError::IncompatibleStore(format!(
                            "the cached identity state is corrupt: {error}"
                        ))
                    })?;
                store.identity_write(&identity_key, identity_json.as_deref())?;
            }
        }
        crate::log_open_phase("cached_identity", cached);
        crate::log_open_phase("open_total", opened);
        Ok(store)
    }

    pub fn identity_read(&self) -> Result<(String, Option<String>), StorageError> {
        let _guard = lock(&self.operation_lock);
        let identity_key = self.identity_key.clone();
        let state = self
            .read_meta_for_identity_unlocked(&self.selector_key, IDENTITY_STATE_META)?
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
    }

    pub fn identity_write(
        &self,
        identity_key: &str,
        identity_json: Option<&str>,
    ) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        let state = serde_json::to_string(&(identity_key, identity_json))
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        let has_origin = self
            .read_tables()?
            .iter()
            .any(|table| table == sql::bootstrap::ORIGIN);
        let replica_id = self.transaction_unlocked(|| {
            self.write_meta_for_identity_unlocked(&self.selector_key, IDENTITY_STATE_META, &state)?;
            if has_origin {
                self.origin_write_for_identity_unlocked(
                    identity_key,
                    OriginKind::Identity,
                    self.selector_key.as_bytes(),
                    state.as_bytes(),
                )?;
                return self
                    .ensure_replica_for_identity_unlocked(identity_key)
                    .map(Some);
            }
            Ok(None)
        })?;
        if self.identity_key.clone() == identity_key {
            if let Some(replica_id) = replica_id {
                *lock(&self.replica_id) = Some(replica_id);
            }
            return Ok(());
        }
        self.identity_key.write(identity_key.to_owned());
        self.commit_seq_key
            .write(commit_seq_key(&self.path_key, identity_key));
        *lock(&self.replica_id) = replica_id;
        lock(&self.absent_mutations).clear();
        *lock(&self.clock) = Clock::new();
        self.reset_commit_seq_cache(self.commit_seq_high_unlocked()?);
        let high = self.creation_time_high_unlocked()?;
        lock(&self.clock).observe(high);
        Ok(())
    }

    pub fn setup(&self, schema: &StoreSchema) -> Result<(), StorageError> {
        let started = Instant::now();
        let result = self.setup_inner(schema);
        crate::log_open_phase("setup", started);
        result
    }

    pub(super) fn setup_inner(&self, schema: &StoreSchema) -> Result<(), StorageError> {
        validate_store_schema(schema)?;
        let current_signature = schema.hash.clone();
        let schema_manifest = serde_json::to_string(schema)
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        let _guard = lock(&self.operation_lock);
        let existing_tables = self.read_tables()?;
        let has_bootstrap = existing_tables
            .iter()
            .any(|table| table == sql::bootstrap::BOOTSTRAP);
        if has_bootstrap {
            let generation = self
                .driver
                .run_row(
                    sql::bootstrap::READ_BOOTSTRAP,
                    vec![text_value(sql::bootstrap::ACTIVE_GENERATION_KEY.to_owned())],
                    |row| {
                        let bytes = blob_at(row, 0)?;
                        let text = std::str::from_utf8(&bytes).map_err(|error| {
                            StorageError::IncompatibleStore(format!(
                                "active generation is not UTF-8: {error}"
                            ))
                        })?;
                        text.parse::<i64>().map_err(|error| {
                            StorageError::IncompatibleStore(format!(
                                "active generation is invalid: {error}"
                            ))
                        })
                    },
                )?
                .ok_or_else(|| {
                    StorageError::IncompatibleStore(
                        "bootstrap has no active generation; the store was preserved".to_owned(),
                    )
                })?;
            self.driver.generation_write(generation);
        }
        if existing_tables.is_empty() {
            self.replace_store_unlocked(
                schema,
                &current_signature,
                &schema_manifest,
                &existing_tables,
            )?;
            self.activate_schema_unlocked(schema)?;
            self.ensure_replica_id_unlocked()?;
            return Ok(());
        }
        if !has_bootstrap {
            return Err(StorageError::IncompatibleStore(
                "the store has no current bootstrap layout; the existing store was preserved"
                    .to_owned(),
            ));
        }
        let active = self
            .bootstrap_contract_read_unlocked(sql::bootstrap::ACTIVE_CONTRACT_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "bootstrap has no active contract; the existing store was preserved".to_owned(),
                )
            })?;
        if !contract_matches_current_layout(&active) {
            return Err(StorageError::IncompatibleStore(
                "the active contract does not match the current exact physical layout; the existing store was preserved"
                    .to_owned(),
            ));
        }
        let requested = StoreContract::for_schema(schema);
        self.leader_fence_validate_for_contract_unlocked(&active)?;
        let active_setup = self.setup_hash_read_unlocked(sql::bootstrap::ACTIVE_SETUP_HASH_KEY)?;
        let requested_setup = Self::target_setup_hash(&active_setup, schema);
        if !active.has_same_candidate_identity(&requested) || requested_setup != active_setup {
            return Err(StorageError::IncompatibleStore(
                "the store contract changed; use the device migration runner instead of direct setup"
                    .to_owned(),
            ));
        }
        self.validate_physical_schema_unlocked(schema)?;
        self.activate_schema_unlocked(schema)?;
        self.ensure_replica_id_unlocked()?;
        Ok(())
    }

    pub(super) fn stored_schema_manifest_unlocked(
        &self,
    ) -> Result<Option<StoreSchema>, StorageError> {
        self.read_meta_unlocked(SCHEMA_MANIFEST_KEY)?
            .map(|manifest| {
                serde_json::from_str(&manifest).map_err(|error| {
                    StorageError::IncompatibleStore(format!(
                        "the stored schema manifest is corrupt: {error}; the existing store was preserved"
                    ))
                })
            })
            .transpose()
    }

    pub(super) fn replace_store_unlocked(
        &self,
        schema: &StoreSchema,
        schema_signature: &str,
        schema_manifest: &str,
        existing_tables: &[String],
    ) -> Result<(), StorageError> {
        let previous_generation = self.driver.generation();
        self.transaction_begin_unlocked()?;
        let written = (|| {
            for table in existing_tables {
                self.driver
                    .execute(&sql::core::drop_table(table), Vec::new())?;
            }
            self.driver
                .execute(sql::bootstrap::CREATE_BOOTSTRAP, Vec::new())?;
            self.driver
                .execute(sql::bootstrap::CREATE_ORIGIN, Vec::new())?;
            self.driver
                .execute(sql::bootstrap::CREATE_ORIGIN_PAYLOAD, Vec::new())?;
            self.write_bootstrap_unlocked(sql::bootstrap::NEXT_GENERATION_KEY, b"2")?;
            self.driver.generation_write(1);
            self.create_system_schema_unlocked()?;
            self.create_doc_schema_unlocked(schema)?;
            self.write_meta_unlocked(SCHEMA_SIGNATURE_KEY, schema_signature)?;
            self.write_meta_unlocked(SCHEMA_MANIFEST_KEY, schema_manifest)?;
            self.write_bootstrap_unlocked(sql::bootstrap::ACTIVE_GENERATION_KEY, b"1")?;
            self.write_bootstrap_unlocked(
                sql::bootstrap::ACTIVE_SETUP_HASH_KEY,
                schema.setup_hash.as_bytes(),
            )?;
            self.write_bootstrap_unlocked(sql::bootstrap::LEADER_FENCE_KEY, b"0")?;
            let contract = serde_json::to_vec(&StoreContract::for_schema(schema))
                .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
            self.write_bootstrap_unlocked(sql::bootstrap::ACTIVE_CONTRACT_KEY, &contract)?;
            Ok(())
        })();
        match written {
            Ok(()) => self.commit_transaction_unlocked()?,
            Err(error) => {
                let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                self.driver.generation_write(previous_generation);
                return Err(combine_rollback(error, rolled));
            }
        }
        *lock(&self.replica_id) = None;
        self.reset_commit_seq_cache(0);
        self.driver.clear_statements();
        Ok(())
    }

    pub(super) fn write_bootstrap_unlocked(
        &self,
        key: &str,
        value: &[u8],
    ) -> Result<(), StorageError> {
        self.driver.execute(
            sql::bootstrap::WRITE_BOOTSTRAP,
            vec![text_value(key.to_owned()), Value::Blob(value.to_vec())],
        )
    }

    pub(super) fn leader_fence_read_unlocked(&self) -> Result<i64, StorageError> {
        let bytes = self
            .bootstrap_read_unlocked(sql::bootstrap::LEADER_FENCE_KEY)?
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

    pub(super) fn leader_fence_validate_for_contract_unlocked(
        &self,
        contract: &StoreContract,
    ) -> Result<(), StorageError> {
        if !contract.has_exact_current_layout() {
            return Err(StorageError::IncompatibleStore(
                "active contract does not match the current exact physical layout; the store was preserved"
                    .to_owned(),
            ));
        }
        self.leader_fence_read_unlocked().map(|_| ())
    }

    pub(super) fn bootstrap_read_unlocked(
        &self,
        key: &str,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        self.driver.run_row(
            sql::bootstrap::READ_BOOTSTRAP,
            vec![text_value(key.to_owned())],
            |row| blob_at(row, 0),
        )
    }

    pub(super) fn bootstrap_i64_read_unlocked(
        &self,
        key: &str,
    ) -> Result<Option<i64>, StorageError> {
        self.bootstrap_read_unlocked(key)?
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

    pub(super) fn bootstrap_contract_read_unlocked(
        &self,
        key: &str,
    ) -> Result<Option<StoreContract>, StorageError> {
        self.bootstrap_read_unlocked(key)?
            .map(|bytes| {
                serde_json::from_slice(&bytes).map_err(|error| {
                    StorageError::IncompatibleStore(format!(
                        "bootstrap {key} contract is corrupt: {error}"
                    ))
                })
            })
            .transpose()
    }

    /// Reads the setup-plan identity without conflating it with the durable layout contract.
    pub(super) fn setup_hash_read_unlocked(&self, key: &str) -> Result<String, StorageError> {
        if let Some(bytes) = self.bootstrap_read_unlocked(key)? {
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

    pub(super) fn target_setup_hash(active_setup_hash: &str, schema: &StoreSchema) -> String {
        if schema.setup_hash.is_empty() {
            active_setup_hash.to_owned()
        } else {
            schema.setup_hash.clone()
        }
    }

    pub(super) fn commit_transaction_unlocked(&self) -> Result<(), StorageError> {
        match self.transaction_commit_unlocked() {
            Ok(()) => Ok(()),
            Err(error) => {
                let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                self.remote_subscription_state_cache_clear_unlocked();
                Err(combine_rollback(error, rolled))
            }
        }
    }

    pub(super) fn transaction_unlocked<T>(
        &self,
        write: impl FnOnce() -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        self.transaction_begin_unlocked()?;
        match write() {
            Ok(value) => match self.transaction_commit_unlocked() {
                Ok(()) => Ok(value),
                Err(error) => {
                    let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                    self.remote_subscription_state_cache_clear_unlocked();
                    Err(combine_rollback(error, rolled))
                }
            },
            Err(error) => {
                let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                self.remote_subscription_state_cache_clear_unlocked();
                Err(combine_rollback(error, rolled))
            }
        }
    }

    pub(super) fn create_system_schema_unlocked(&self) -> Result<(), StorageError> {
        for statement in sql::bootstrap::generation_layout_manifest() {
            self.driver.execute(statement, Vec::new())?;
        }
        Ok(())
    }

    pub(super) fn create_doc_schema_unlocked(
        &self,
        schema: &StoreSchema,
    ) -> Result<(), StorageError> {
        for table in &schema.tables {
            self.create_doc_table_unlocked(table)?;
        }
        Ok(())
    }

    pub(super) fn reset_candidate_projection_unlocked(
        &self,
        schema: &StoreSchema,
        generation: i64,
    ) -> Result<(), StorageError> {
        let prefix = format!("g{generation}__");
        // The CRDT repository is copied from the source generation, not rebuilt from origins, so
        // the reset must leave it standing or the target projection loses every CRDT field value.
        let repository = sql::bootstrap::crdt_repository_tables(generation);
        let replicas = sql::bootstrap::replica_table(generation);
        for table in self.read_tables()? {
            if table.starts_with(&prefix) && !repository.contains(&table) && table != replicas {
                self.driver
                    .execute(&sql::core::drop_table(&table), Vec::new())?;
            }
        }
        self.create_system_schema_unlocked()?;
        self.create_doc_schema_unlocked(schema)?;
        let manifest = serde_json::to_string(schema)
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        self.write_meta_unlocked(SCHEMA_SIGNATURE_KEY, &schema.hash)?;
        self.write_meta_unlocked(SCHEMA_MANIFEST_KEY, &manifest)?;
        // A completed copy is only a claim about tables that still exist. Rewinding it here keeps
        // the claim honest across every reset, including one that inherits a generation whose
        // repository an earlier release dropped. A replayed copy must therefore rewrite a
        // repository that survived, so every copy write is idempotent: manifests and checkpoints
        // upsert, and effects transplant through `crdt_effect_copy_unlocked` rather than through the
        // append whose primary key would reject the surviving rows.
        self.write_bootstrap_unlocked(sql::bootstrap::CANDIDATE_COPY_STATE_KEY, b"pending")?;
        self.driver.execute(
            sql::bootstrap::DELETE_BOOTSTRAP,
            vec![text_value(
                sql::bootstrap::CANDIDATE_COPY_CURSOR_KEY.to_owned(),
            )],
        )?;
        self.write_bootstrap_unlocked(sql::bootstrap::CANDIDATE_MATERIALIZE_STATE_KEY, b"pending")?;
        self.driver.execute(
            sql::bootstrap::DELETE_BOOTSTRAP,
            vec![text_value(
                sql::bootstrap::CANDIDATE_MATERIALIZE_CURSOR_KEY.to_owned(),
            )],
        )
    }

    pub(super) fn create_doc_table_unlocked(&self, table: &TableDef) -> Result<(), StorageError> {
        self.driver
            .execute(&sql::documents::create_doc_table(table), Vec::new())?;
        self.write_doc_indexes_unlocked(table)
    }

    pub(super) fn write_doc_indexes_unlocked(&self, table: &TableDef) -> Result<(), StorageError> {
        self.driver.execute(
            &sql::documents::create_doc_index(&table.name, "by_id", &["id".to_owned()])?,
            Vec::new(),
        )?;
        for index in &table.indexes {
            let columns = index.columns.as_ref().unwrap_or(&index.fields);
            if is_built_in_index(&index.name, columns) {
                continue;
            }
            self.driver.execute(
                &sql::documents::create_doc_index(
                    &table.name,
                    &index.name,
                    &physical_index_columns(columns),
                )?,
                Vec::new(),
            )?;
        }
        Ok(())
    }

    pub(super) fn activate_schema_unlocked(
        &self,
        schema: &StoreSchema,
    ) -> Result<(), StorageError> {
        self.reset_commit_seq_cache(self.commit_seq_high_unlocked()?);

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
        *lock(&self.tables) = tables;
        lock(&self.plans).clear();
        let high = self.creation_time_high_unlocked()?;
        lock(&self.clock).observe(high);
        Ok(())
    }

    /// The next monotonic creation time. Mirrors `clock.read()`.
    /// Calling this consumes a clock tick immediately, even if no commit follows.
    pub fn clock_read(&self) -> Result<f64, StorageError> {
        let wall = wall_ms()?;
        Ok(lock(&self.clock).now(wall))
    }

    /// Advance the private browser-coordinator leadership fence and return its exact decimal
    /// representation. The counter is a string at the binding boundary so JavaScript never rounds
    /// values above `Number.MAX_SAFE_INTEGER`.
    pub fn leader_fence_write(&self) -> Result<String, StorageError> {
        let _guard = lock(&self.operation_lock);
        let active = self
            .bootstrap_contract_read_unlocked(sql::bootstrap::ACTIVE_CONTRACT_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "active contract is missing; the store was preserved".to_owned(),
                )
            })?;
        if !contract_matches_current_layout(&active) {
            return Err(StorageError::IncompatibleStore(
                "leader fence requires the public store contract; the store was preserved"
                    .to_owned(),
            ));
        }
        self.leader_fence_validate_for_contract_unlocked(&active)?;
        self.driver
            .execute("PRAGMA synchronous = FULL", Vec::new())?;
        let advanced = self.transaction_unlocked(|| {
            let next = self
                .leader_fence_read_unlocked()?
                .checked_add(1)
                .ok_or_else(|| {
                    StorageError::IncompatibleStore(
                        "leader fence overflow; the store was preserved".to_owned(),
                    )
                })?;
            let encoded = next.to_string();
            self.write_bootstrap_unlocked(sql::bootstrap::LEADER_FENCE_KEY, encoded.as_bytes())?;
            Ok(encoded)
        });
        let restored = self
            .driver
            .execute("PRAGMA synchronous = NORMAL", Vec::new());
        match advanced {
            Ok(value) => {
                // The fence transaction has already published this term. Restoring the connection
                // performance mode cannot change ownership, so it must not turn a successful claim
                // into an apparent failure.
                drop(restored);
                Ok(value)
            }
            Err(error) => {
                drop(restored);
                Err(error)
            }
        }
    }

    /// Lists every table name so setup can distinguish a new store from an incompatible one.
    pub(super) fn read_tables(&self) -> Result<Vec<String>, StorageError> {
        let mut names = Vec::new();
        self.driver
            .run_rows(sql::bootstrap::LIST_TABLES, Vec::new(), |row| {
                names.push(text_at(row, 0)?);
                Ok(())
            })?;
        Ok(names)
    }

    pub(super) fn validate_physical_schema_unlocked(
        &self,
        schema: &StoreSchema,
    ) -> Result<(), StorageError> {
        for table in &schema.tables {
            let columns = self.read_doc_columns_unlocked(&table.name)?;
            require_doc_base_columns(&table.name, &columns)?;
            let mut expected = ["id", "identity_key", "creation_time_ms", "data"]
                .into_iter()
                .collect::<FxHashSet<_>>();
            expected.extend(table.columns.iter().map(|column| column.name.as_str()));
            if columns.iter().map(String::as_str).collect::<FxHashSet<_>>() != expected {
                return Err(StorageError::IncompatibleStore(format!(
                    "the physical columns for {} do not match the active contract; the store was preserved",
                    table.name
                )));
            }
            if self.read_doc_indexes_unlocked(table)? != expected_doc_indexes(table) {
                return Err(StorageError::IncompatibleStore(format!(
                    "the physical indexes for {} do not match the active contract; the store was preserved",
                    table.name
                )));
            }
        }
        Ok(())
    }

    pub(super) fn read_doc_columns_unlocked(
        &self,
        table: &str,
    ) -> Result<FxHashSet<String>, StorageError> {
        let mut columns = FxHashSet::default();
        self.driver.run_rows(
            &sql::documents::read_doc_columns(table)?,
            Vec::new(),
            |row| {
                columns.insert(text_at(row, 1)?);
                Ok(())
            },
        )?;
        Ok(columns)
    }

    pub(super) fn read_doc_indexes_unlocked(
        &self,
        table: &TableDef,
    ) -> Result<FxHashMap<String, Vec<String>>, StorageError> {
        let prefix = sql::bootstrap::generation_identifier(
            &format!("ix__{}__", table.name),
            self.driver.generation(),
        )
        .to_ascii_lowercase();
        let mut names = Vec::new();
        self.driver.run_rows(
            &sql::documents::read_doc_indexes(&table.name)?,
            Vec::new(),
            |row| {
                let name = text_at(row, 1)?.to_ascii_lowercase();
                if let Some(index) = name.strip_prefix(&prefix) {
                    names.push(index.to_owned());
                }
                Ok(())
            },
        )?;
        let mut indexes = FxHashMap::default();
        for name in names {
            let mut columns = Vec::new();
            self.driver.run_rows(
                &sql::documents::read_doc_index_columns(&table.name, &name)?,
                Vec::new(),
                |row| {
                    columns.push(text_at(row, 2)?);
                    Ok(())
                },
            )?;
            indexes.insert(name, columns);
        }
        Ok(indexes)
    }

    pub(super) fn read_meta_unlocked(&self, key: &str) -> Result<Option<String>, StorageError> {
        self.read_meta_for_identity_unlocked(STORE_META_IDENTITY, key)
    }

    pub(super) fn read_meta_for_identity_unlocked(
        &self,
        identity_key: &str,
        key: &str,
    ) -> Result<Option<String>, StorageError> {
        self.driver.run_row(
            sql::ledger::read_meta(),
            vec![
                text_value(identity_key.to_owned()),
                text_value(key.to_owned()),
            ],
            |row| text_at(row, 0),
        )
    }

    pub(super) fn write_meta_unlocked(&self, key: &str, value: &str) -> Result<(), StorageError> {
        self.write_meta_for_identity_unlocked(STORE_META_IDENTITY, key, value)
    }

    pub(super) fn write_meta_for_identity_unlocked(
        &self,
        identity_key: &str,
        key: &str,
        value: &str,
    ) -> Result<(), StorageError> {
        self.driver.execute(
            sql::ledger::write_meta(),
            vec![
                text_value(identity_key.to_owned()),
                text_value(key.to_owned()),
                text_value(value.to_owned()),
            ],
        )
    }

    #[cfg(any(test, feature = "testkit"))]
    #[doc(hidden)]
    pub fn execute_sql_for_test(&self, sql: &str) {
        self.driver.execute(sql, Vec::new()).unwrap();
        self.driver.clear_statements();
    }

    #[cfg(any(test, feature = "testkit"))]
    #[doc(hidden)]
    pub fn leader_fence_debug_write(&self, value: &[u8]) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| {
            self.write_bootstrap_unlocked(sql::bootstrap::LEADER_FENCE_KEY, value)
        })
    }

    #[cfg(any(test, feature = "testkit"))]
    #[doc(hidden)]
    pub fn leader_fence_debug_delete(&self) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| {
            self.driver.execute(
                sql::bootstrap::DELETE_BOOTSTRAP,
                vec![text_value(sql::bootstrap::LEADER_FENCE_KEY.to_owned())],
            )
        })
    }

    pub(super) fn creation_time_floor_key(&self) -> String {
        format!(
            "{}{}",
            sql::bootstrap::CREATION_TIME_FLOOR_PREFIX,
            self.identity_key.clone()
        )
    }

    pub(super) fn creation_time_floor_read_unlocked(&self) -> Result<Option<f64>, StorageError> {
        let key = self.creation_time_floor_key();
        self.bootstrap_read_unlocked(&key)?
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

    /// Raise the durable floor to `value`, writing only when it actually advances. `f64`'s
    /// `Display` is the shortest form that parses back to the same bits, so the stored decimal
    /// recovers the exact tick — an understated floor would let the clock re-mint a
    /// `creation_time_ms` a live row already holds.
    pub(super) fn creation_time_floor_raise_unlocked(
        &self,
        value: f64,
    ) -> Result<(), StorageError> {
        if !value.is_finite() || value <= 0.0 {
            return Ok(());
        }
        let stored = self.creation_time_floor_read_unlocked()?.unwrap_or(0.0);
        if value <= stored {
            return Ok(());
        }
        self.write_bootstrap_unlocked(
            &self.creation_time_floor_key(),
            value.to_string().as_bytes(),
        )
    }

    /// Note a `creation_time_ms` about to be bound into a document row. Held in memory until the
    /// enclosing transaction commits.
    pub(super) fn creation_time_note_unlocked(&self, value: f64) {
        if !value.is_finite() {
            return;
        }
        let mut pending = lock(&self.creation_time_pending);
        if value > *pending {
            *pending = value;
        }
    }

    /// The clock floor to seed on open. Reads the durable watermark; a store written before this
    /// build has no watermark yet, so it pays the old partition walk exactly once and persists the
    /// result. An empty scan is left unpersisted so an unpublished candidate generation, whose doc
    /// tables are still empty, cannot pin the floor below the published generation's rows.
    pub(super) fn creation_time_high_unlocked(&self) -> Result<f64, StorageError> {
        if let Some(floor) = self.creation_time_floor_read_unlocked()? {
            return Ok(floor);
        }
        let scanned = self.max_creation_time_unlocked()?;
        self.creation_time_floor_raise_unlocked(scanned)?;
        Ok(scanned)
    }

    pub(super) fn commit_seq_high_key(&self) -> String {
        format!(
            "{}{}",
            sql::bootstrap::COMMIT_SEQ_HIGH_PREFIX,
            self.identity_key.clone()
        )
    }

    pub(super) fn commit_seq_high_read_unlocked(&self) -> Result<Option<i64>, StorageError> {
        let key = self.commit_seq_high_key();
        self.bootstrap_read_unlocked(&key)?
            .map(|bytes| {
                let text = std::str::from_utf8(&bytes).map_err(|error| {
                    StorageError::IncompatibleStore(format!(
                        "bootstrap {key} is not UTF-8: {error}"
                    ))
                })?;
                text.parse::<i64>().map_err(|error| {
                    StorageError::IncompatibleStore(format!(
                        "bootstrap {key} is not a commit sequence: {error}"
                    ))
                })
            })
            .transpose()
    }

    /// Raise the durable mark to `value`, writing only when it actually advances. Raise-only in
    /// both directions of the comparison: a caller holding a stale or candidate-local view can
    /// never lower a mark the published rows already justify.
    pub(super) fn commit_seq_high_raise_unlocked(&self, value: i64) -> Result<(), StorageError> {
        if value <= 0 {
            return Ok(());
        }
        if value <= self.commit_seq_high_read_unlocked()?.unwrap_or(0) {
            return Ok(());
        }
        self.write_bootstrap_unlocked(&self.commit_seq_high_key(), value.to_string().as_bytes())
    }

    /// Note a commit sequence that has been allocated, or is about to be bound into a ledger row.
    /// Held in memory until the enclosing transaction commits.
    pub(super) fn commit_seq_note_unlocked(&self, value: i64) {
        let mut pending = lock(&self.commit_seq_pending);
        if value > *pending {
            *pending = value;
        }
    }

    /// The commit sequence to seed the process cache with. Reads the durable mark; a store written
    /// before this build has none yet, so it pays the old four-way aggregate exactly once and
    /// persists the result. A zero scan is left unpersisted, so an unpublished candidate
    /// generation whose ledger tables are still empty cannot pin the mark below the published
    /// generation's rows — and, because the mark only ever raises, neither can a candidate whose
    /// replay is merely incomplete.
    pub(super) fn commit_seq_high_unlocked(&self) -> Result<i64, StorageError> {
        if let Some(high) = self.commit_seq_high_read_unlocked()? {
            return Ok(high);
        }
        let scanned = self.max_commit_seq_unlocked()?;
        self.commit_seq_high_raise_unlocked(scanned)?;
        Ok(scanned)
    }

    /// The `MAX(commit_seq)` union the durable mark replaced. Still the answer to "what is the
    /// highest sequence a row currently holds", which is a different question from "what is the
    /// highest sequence this store has handed out" and is what [`Self::ledger_delete`] needs.
    pub(super) fn max_commit_seq_unlocked(&self) -> Result<i64, StorageError> {
        Ok(self
            .driver
            .run_row(
                sql::ledger::max_commit_seq(),
                max_commit_seq_params(&self.identity_key.clone()),
                |row| int_at(row, 0),
            )?
            .unwrap_or(0))
    }

    pub(super) fn transaction_begin_unlocked(&self) -> Result<(), StorageError> {
        *lock(&self.creation_time_pending) = 0.0;
        *lock(&self.commit_seq_pending) = 0;
        self.driver
            .execute(sql::bootstrap::BEGIN_TRANSACTION, Vec::new())
    }

    /// Flush the creation-time floor and the commit-sequence mark into the open transaction, then
    /// commit. Each mark and the rows it covers are made durable atomically: a crash between them
    /// would leave a store whose clock re-mints times its own rows already hold, or whose next
    /// commit claims a sequence an existing commit already carries.
    pub(super) fn transaction_commit_unlocked(&self) -> Result<(), StorageError> {
        let creation_time = *lock(&self.creation_time_pending);
        self.creation_time_floor_raise_unlocked(creation_time)?;
        let commit_seq = *lock(&self.commit_seq_pending);
        self.commit_seq_high_raise_unlocked(commit_seq)?;
        self.driver.execute(sql::bootstrap::COMMIT, Vec::new())
    }

    pub(super) fn max_creation_time_unlocked(&self) -> Result<f64, StorageError> {
        let names: Vec<String> = lock(&self.tables).keys().cloned().collect();
        let mut max = 0.0_f64;
        for name in names {
            debug_assert!(is_valid_ident(&name));
            let sql = sql::documents::doc_watermark(&name);
            let params = vec![text_value(self.identity_key.clone())];
            let m = self
                .driver
                .run_row(&sql, params, |row| match row.get_value(0) {
                    Value::Null => Ok(None),
                    _ => real_at(row, 0).map(Some),
                })?;
            if let Some(Some(m)) = m {
                if m > max {
                    max = m;
                }
            }
        }
        Ok(max)
    }

    pub fn clear(&self) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        let identity_key = self.identity_key.clone();
        // Every surface below the origin ledger is generation-scoped and so is cleared only in the
        // bound generation, while the ledger is store-global. Under a bound candidate the two
        // disagree: the published generation would keep its rows and lose the origins they are
        // rebuilt from, which the next migration turns into silent loss of data the user never
        // asked to clear.
        if self.bootstrap_i64_read_unlocked(sql::bootstrap::ACTIVE_GENERATION_KEY)?
            != Some(self.driver.generation())
        {
            return Err(StorageError::Unsatisfiable(
                "cannot clear while a candidate generation is bound".to_owned(),
            ));
        }
        let replica_id = create_replica_id()?;
        self.driver
            .execute(sql::bootstrap::CREATE_ORIGIN_PAYLOAD_REACHABLE, Vec::new())?;
        self.transaction_begin_unlocked()?;
        let cleared: Result<(), StorageError> = (|| {
            let names: Vec<String> = lock(&self.tables).keys().cloned().collect();
            for name in names {
                debug_assert!(is_valid_ident(&name));
                self.driver.execute(
                    &sql::documents::clear_docs(&name),
                    vec![text_value(self.identity_key.clone())],
                )?;
            }
            for sql in [
                sql::bootstrap::CLEAR_ORIGIN,
                sql::ledger::clear_commits(),
                sql::ledger::clear_mutations(),
                sql::ledger::clear_blobs(),
                sql::revisions::clear_revs(),
                sql::revisions::clear_dirty_heads(),
                sql::crdt_state::clear_crdt_manifest(),
                sql::crdt_state::clear_crdt_change_versions(),
                sql::crdt_state::clear_crdt_refusals(),
                sql::crdt_state::clear_crdt_effects(),
                sql::crdt_state::clear_crdt_checkpoint(),
                sql::crdt_state::clear_local_fields(),
                sql::projections::clear_projections(),
                sql::projections::clear_memberships(),
                sql::projections::clear_results(),
                sql::replication::clear_replicas(),
                sql::assets::clear_files(),
                sql::replication::clear_id_mappings(),
                sql::assets::clear_uploads(),
                sql::replication::clear_remote(),
                sql::schedules::clear_schedules(),
            ] {
                self.driver
                    .execute(sql, vec![text_value(self.identity_key.clone())])?;
            }
            self.origin_payload_orphan_delete_unlocked()?;
            // The one place the durable mark may fall. Every row it stood for is deleted in this
            // same transaction, so dropping the key cannot understate anything: a later open finds
            // no key, scans an empty ledger, and gets the zero the in-memory reset already assumes.
            self.driver.execute(
                sql::bootstrap::DELETE_BOOTSTRAP,
                vec![text_value(self.commit_seq_high_key())],
            )?;
            self.write_replica_for_identity_unlocked(&identity_key, replica_id)?;
            Ok(())
        })();
        match cleared {
            Ok(()) => match self.transaction_commit_unlocked() {
                Ok(()) => {
                    *lock(&self.replica_id) = Some(replica_id);
                    self.reset_commit_seq_cache(0);
                    Ok(())
                }
                Err(e) => {
                    let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                    self.remote_subscription_state_cache_clear_unlocked();
                    Err(combine_rollback(e, rolled))
                }
            },
            Err(e) => {
                let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                self.remote_subscription_state_cache_clear_unlocked();
                Err(combine_rollback(e, rolled))
            }
        }
    }

    /// Fold the WAL into the main database file and truncate it, so the next open replays nothing.
    pub fn wal_write(&self) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.driver.wal_write()
    }

    /// Run a `PRAGMA` and return its first integer column, for the memory harness to read back the
    /// tuned page-cache bound and to model the wasm ceiling on native hardware.
    #[cfg(any(test, feature = "testkit"))]
    pub fn pragma_read(&self, sql: &str) -> Result<Option<i64>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.driver
            .run_row(sql, Vec::new(), |row| match row.get_value(0) {
                turso_core::Value::Numeric(turso_core::Numeric::Integer(value)) => Ok(*value),
                _ => Ok(0),
            })
    }

    #[cfg(any(test, feature = "testkit"))]
    pub fn active_contract_debug_read(&self) -> Result<StoreContract, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.bootstrap_contract_read_unlocked(sql::bootstrap::ACTIVE_CONTRACT_KEY)?
            .ok_or_else(|| StorageError::IncompatibleStore("active contract is missing".to_owned()))
    }

    /// Reads the published setup-plan identity without exposing bootstrap internals to bindings.
    #[cfg(any(test, feature = "testkit"))]
    pub fn active_setup_hash_debug_read(&self) -> Result<String, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.bootstrap_contract_read_unlocked(sql::bootstrap::ACTIVE_CONTRACT_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore("active contract is missing".to_owned())
            })?;
        self.setup_hash_read_unlocked(sql::bootstrap::ACTIVE_SETUP_HASH_KEY)
    }

    #[cfg(any(test, feature = "testkit"))]
    pub fn contract_layout_hash_debug_write(&self, hash: &str) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        let mut contract = self
            .bootstrap_contract_read_unlocked(sql::bootstrap::ACTIVE_CONTRACT_KEY)?
            .ok_or_else(|| StorageError::Unsatisfiable("active contract is missing".to_owned()))?;
        hash.clone_into(&mut contract.bootstrap_layout_hash);
        let encoded = serde_json::to_vec(&contract)
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        self.transaction_unlocked(|| {
            self.write_bootstrap_unlocked(sql::bootstrap::ACTIVE_CONTRACT_KEY, &encoded)
        })
    }

    /// Removes the active contract so tests can prove it is never fabricated from the target.
    #[cfg(any(test, feature = "testkit"))]
    pub fn active_contract_debug_delete(&self) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.driver.execute(
            sql::bootstrap::DELETE_BOOTSTRAP,
            vec![text_value(sql::bootstrap::ACTIVE_CONTRACT_KEY.to_owned())],
        )
    }

    /// Removes the durable creation-time watermark, reproducing a store written before the
    /// watermark existed so tests can prove the one-time recovery scan still floors the clock.
    #[cfg(any(test, feature = "testkit"))]
    pub fn creation_time_floor_debug_delete(&self) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.driver.execute(
            sql::bootstrap::DELETE_BOOTSTRAP,
            vec![text_value(self.creation_time_floor_key())],
        )
    }

    #[cfg(any(test, feature = "testkit"))]
    pub fn creation_time_floor_debug_read(&self) -> Result<Option<f64>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.creation_time_floor_read_unlocked()
    }

    /// The `MAX(creation_time_ms)` partition walk the durable watermark replaced, kept as the
    /// oracle tests compare the watermark against.
    #[cfg(any(test, feature = "testkit"))]
    pub fn max_creation_time_debug_scan(&self) -> Result<f64, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.max_creation_time_unlocked()
    }

    /// Removes the durable commit-sequence mark, reproducing a store written before the mark
    /// existed so tests can prove the one-time recovery aggregate still seeds the sequence.
    #[cfg(any(test, feature = "testkit"))]
    pub fn commit_seq_high_debug_delete(&self) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.driver.execute(
            sql::bootstrap::DELETE_BOOTSTRAP,
            vec![text_value(self.commit_seq_high_key())],
        )
    }

    #[cfg(any(test, feature = "testkit"))]
    pub fn commit_seq_high_debug_read(&self) -> Result<Option<i64>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.commit_seq_high_read_unlocked()
    }

    /// The four-way `MAX(commit_seq)` union the durable mark replaced on the open path, kept as
    /// the oracle tests compare the mark against.
    #[cfg(any(test, feature = "testkit"))]
    pub fn max_commit_seq_debug_scan(&self) -> Result<i64, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.max_commit_seq_unlocked()
    }

    /// The SQL every statement prepared since the last statement-cache clear, so a test can assert
    /// what a code path issued rather than how long it took.
    #[cfg(any(test, feature = "testkit"))]
    pub fn statement_sql_debug(&self) -> Vec<String> {
        self.driver.statement_sql_debug()
    }

    /// The sole allocator of a commit sequence. Every sequence it hands out is noted, so the
    /// durable mark covers what was allocated rather than only what reached a row: an allocation
    /// whose commit row is suppressed (`CommitOptions::is_local`) still names a position the
    /// dirty head and any later ledger row refer to.
    pub(super) fn reserve_commit_seq_unlocked(&self) -> Result<i64, StorageError> {
        let key = self.commit_seq_key.clone();
        let next = if let Some(max_seq) = lock(&COMMIT_SEQ_CACHE).get_mut(&key) {
            *max_seq += 1;
            *max_seq
        } else {
            let next = self.commit_seq_high_unlocked()? + 1;
            lock(&COMMIT_SEQ_CACHE).insert(key, next);
            next
        };
        self.commit_seq_note_unlocked(next);
        Ok(next)
    }

    pub(super) fn observe_commit_seq(&self, commit_seq: i64) {
        let mut cache = lock(&COMMIT_SEQ_CACHE);
        let entry = cache.entry(self.commit_seq_key.clone()).or_insert(0);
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
        lock(&COMMIT_SEQ_CACHE).insert(self.commit_seq_key.clone(), max_seq);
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
        lock(&self.tables)
            .get(table)
            .cloned()
            .ok_or_else(|| StorageError::InvalidIdent(table.to_owned()))
    }

    pub(super) fn plan(
        &self,
        key: String,
        build: impl FnOnce() -> Result<ReadPlan, StorageError>,
    ) -> Result<Arc<ReadPlan>, StorageError> {
        if let Some(plan) = lock(&self.plans).get(&key) {
            return Ok(plan.clone());
        }
        let plan = Arc::new(build()?);
        lock(&self.plans).insert(key, plan.clone());
        Ok(plan)
    }
}
