use super::documents::TableRuntime;
#[cfg(not(target_arch = "wasm32"))]
use super::owner_lease;
use super::{
    bootstrap_i64_read, contract_matches_current_layout, replica_id_create, sql, text_value, Arc,
    Clock, CommitResult, Driver, EmbeddedStore, FxHashMap, FxHashSet, Guarded, Ident, Ordering,
    ReadPlan, StorageError, StoreContract, StoreSchema, TableDef, TablePlacement, Txn, Value, Weak,
    COMMIT_SEQ_CACHE, IDENTITY_STATE_META, NEXT_STORE_INSTANCE, SCHEMA_MANIFEST_KEY,
    SCHEMA_SIGNATURE_KEY, STORE_META_IDENTITY,
};

pub(super) struct MutableKey(Guarded<String>);

impl MutableKey {
    pub(super) fn new(value: String) -> Self {
        Self(Guarded::new(value))
    }

    pub(super) fn read(&self) -> String {
        self.0.lock().clone()
    }

    pub(super) fn write(&self, value: String) {
        *self.0.lock() = value;
    }
}

impl From<&MutableKey> for String {
    fn from(key: &MutableKey) -> Self {
        key.read()
    }
}

/// Refuses a store whose bootstrap layout is missing, corrupt, or not the current one, and
/// activates its generation on the driver otherwise.
fn validate_layout(driver: &Driver) -> Result<(), StorageError> {
    let mut has_tables = false;
    let mut has_bootstrap = false;
    driver.run_rows(sql::bootstrap::LIST_TABLES, Vec::new(), |row| {
        has_tables = true;
        if row.text_ref(0)? == sql::bootstrap::BOOTSTRAP {
            has_bootstrap = true;
        }
        Ok(())
    })?;
    if has_tables && !has_bootstrap {
        return Err(StorageError::IncompatibleStore(
            "the store has no current bootstrap layout; the store was preserved".to_owned(),
        ));
    }
    if !has_bootstrap {
        return Ok(());
    }
    let active_contract = driver
        .run_row(
            sql::bootstrap::READ_BOOTSTRAP,
            vec![text_value(sql::bootstrap::ACTIVE_CONTRACT_KEY)],
            |row| {
                let bytes = row.blob(0)?;
                serde_json::from_slice::<StoreContract>(bytes).map_err(|error| {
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
    let generation = bootstrap_i64_read(driver, sql::bootstrap::ACTIVE_GENERATION_KEY)?
        .ok_or_else(|| {
            StorageError::IncompatibleStore(
                "bootstrap has no active generation; the store was preserved".to_owned(),
            )
        })?;
    driver.generation_write(generation);
    Ok(())
}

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
    pub fn open(path: &str) -> Result<Self, StorageError> {
        Self::open_with_identity_key(path, "")
    }

    pub fn open_with_identity_key(path: &str, identity_key: &str) -> Result<Self, StorageError> {
        let path_key = lock_key(path);
        let operation_lock = path_lock(path);
        #[cfg(not(target_arch = "wasm32"))]
        let owner_lease = owner_lease(path, &path_key)?;
        let driver = {
            let _guard = operation_lock.lock();
            Driver::open(path)?
        };
        validate_layout(&driver)?;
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
            tables: Guarded::new(FxHashMap::default()),
            plans: Guarded::new(FxHashMap::default()),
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
            hydrations: std::sync::atomic::AtomicUsize::new(0),
            candidate_seed_source: Guarded::new(None),
            wal_checkpoint_due: super::AtomicBool::new(false),
        })
    }

    pub fn open_with_cached_identity_key(
        path: &str,
        selector_key: &str,
        default_identity_key: &str,
    ) -> Result<Self, StorageError> {
        let mut store = Self::open_with_identity_key(path, default_identity_key)?;
        selector_key.clone_into(&mut store.selector_key);
        let tables = store.read_tables()?;
        let meta_table =
            sql::bootstrap::generation_identifier(sql::ledger::META, store.driver.generation());
        if tables.iter().any(|table| table == &meta_table) {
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

    pub fn setup(&self, schema: &StoreSchema) -> Result<(), StorageError> {
        self.setup_inner(schema)
    }

    fn setup_inner(&self, schema: &StoreSchema) -> Result<(), StorageError> {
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
            let generation = txn
                .driver
                .run_row(
                    sql::bootstrap::READ_BOOTSTRAP,
                    vec![text_value(sql::bootstrap::ACTIVE_GENERATION_KEY.to_owned())],
                    |row| {
                        let bytes = row.blob(0)?;
                        let text = std::str::from_utf8(bytes).map_err(|error| {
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
            txn.driver.generation_write(generation);
        }
        if existing_tables.is_empty() {
            txn.replace_store(
                schema,
                &current_signature,
                &schema_manifest,
                &existing_tables,
            )?;
            txn.activate_schema(schema)?;
            txn.ensure_replica_id()?;
            return Ok(());
        }
        if !has_bootstrap {
            return Err(StorageError::IncompatibleStore(
                "the store has no current bootstrap layout; the existing store was preserved"
                    .to_owned(),
            ));
        }
        let active = txn
            .bootstrap_contract_read(sql::bootstrap::ACTIVE_CONTRACT_KEY)?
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
        txn.leader_fence_validate_for_contract(&active)?;
        let active_setup = txn.setup_hash_read(sql::bootstrap::ACTIVE_SETUP_HASH_KEY)?;
        let requested_setup = Self::target_setup_hash(&active_setup, schema);
        if !active.has_same_candidate_identity(&requested) || requested_setup != active_setup {
            return Err(StorageError::IncompatibleStore(
                "the store contract changed; use the device migration runner instead of direct setup"
                    .to_owned(),
            ));
        }
        txn.validate_physical_schema(schema)?;
        txn.activate_schema(schema)?;
        txn.ensure_replica_id()?;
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

    pub(super) fn commit_seq_high_key(&self) -> String {
        format!(
            "{}{}",
            sql::bootstrap::COMMIT_SEQ_HIGH_PREFIX,
            self.identity_key.read()
        )
    }

    pub fn clear(&self) -> Result<(), StorageError> {
        let txn = self.lock();
        let identity_key = txn.identity_key.read();
        if txn.bootstrap_i64_read(sql::bootstrap::ACTIVE_GENERATION_KEY)?
            != Some(txn.driver.generation())
        {
            return Err(StorageError::Unsatisfiable(
                "cannot clear while a candidate generation is bound".to_owned(),
            ));
        }
        let replica_id = replica_id_create()?;
        txn.driver
            .execute(sql::bootstrap::CREATE_ORIGIN_PAYLOAD_REACHABLE, Vec::new())?;
        txn.atomic(|| {
            let names: Vec<String> = txn.store().tables.lock().keys().cloned().collect();
            for name in names {
                debug_assert!(Ident::decode(&name).is_ok());
                txn.driver.execute(
                    &sql::documents::clear_docs(&name),
                    vec![text_value(txn.identity_key)],
                )?;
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
                sql::schedules::CLEAR_SCHEDULES,
            ] {
                txn.driver
                    .execute(sql, vec![text_value(txn.identity_key)])?;
            }
            txn.origin_payload_orphan_delete()?;
            txn.driver.execute(
                sql::bootstrap::DELETE_BOOTSTRAP,
                vec![text_value(txn.store().commit_seq_high_key())],
            )?;
            txn.write_replica_for_identity(&identity_key, replica_id)?;
            Ok(())
        })?;
        *txn.store().replica_id.lock() = Some(replica_id);
        txn.store().reset_commit_seq_cache(0);
        Ok(())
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

    pub(super) fn plan(
        &self,
        key: String,
        build: impl FnOnce() -> Result<ReadPlan, StorageError>,
    ) -> Result<Arc<ReadPlan>, StorageError> {
        if let Some(plan) = self.plans.lock().get(&key) {
            return Ok(plan.clone());
        }
        let plan = Arc::new(build()?);
        self.plans.lock().insert(key, plan.clone());
        Ok(plan)
    }
}

impl Txn<'_> {
    pub(super) fn stored_schema_manifest(&self) -> Result<Option<StoreSchema>, StorageError> {
        self.read_meta(SCHEMA_MANIFEST_KEY)?
            .map(|manifest| {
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
            self.driver
                .execute(sql::bootstrap::CREATE_BOOTSTRAP, Vec::new())?;
            self.driver
                .execute(sql::bootstrap::CREATE_ORIGIN, Vec::new())?;
            self.driver
                .execute(sql::bootstrap::CREATE_ORIGIN_PAYLOAD, Vec::new())?;
            self.write_bootstrap(sql::bootstrap::NEXT_GENERATION_KEY, b"2")?;
            self.driver.generation_write(1);
            self.create_system_schema()?;
            self.create_doc_schema(schema)?;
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
                let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                self.driver.generation_write(previous_generation);
                return Err(error.with_rollback(rolled));
            }
        }
        *self.store().replica_id.lock() = None;
        self.store().reset_commit_seq_cache(0);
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

    pub(super) fn leader_fence_validate_for_contract(
        &self,
        contract: &StoreContract,
    ) -> Result<(), StorageError> {
        if !contract.has_exact_current_layout() {
            return Err(StorageError::IncompatibleStore(
                "active contract does not match the current exact physical layout; the store was preserved"
                    .to_owned(),
            ));
        }
        self.leader_fence_read().map(|_| ())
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
                let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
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
                    let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                    self.rolled_back();
                    Err(error.with_rollback(rolled))
                }
            },
            Err(error) => {
                let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                self.rolled_back();
                Err(error.with_rollback(rolled))
            }
        }
    }

    /// Drop what a rolled-back transaction primed: the subscription state cache, and the fields
    /// it cached at versions that never became durable.
    pub(super) fn rolled_back(&self) {
        self.remote_subscription_state_cache_clear();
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

    pub(super) fn create_doc_schema(&self, schema: &StoreSchema) -> Result<(), StorageError> {
        for table in &schema.tables {
            self.create_doc_table(table)?;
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
        self.create_system_schema()?;
        self.create_doc_schema(schema)?;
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

    pub(super) fn create_doc_table(&self, table: &TableDef) -> Result<(), StorageError> {
        self.driver
            .execute(&sql::documents::create_doc_table(table), Vec::new())?;
        self.write_doc_indexes(table)
    }

    pub(super) fn write_doc_indexes(&self, table: &TableDef) -> Result<(), StorageError> {
        self.driver.execute(
            &sql::documents::create_doc_index(&table.name, "by_id", &["id".to_owned()])?,
            Vec::new(),
        )?;
        for index in &table.indexes {
            if index.built_in() {
                continue;
            }
            self.driver.execute(
                &sql::documents::create_doc_index(&table.name, &index.name, &index.physical())?,
                Vec::new(),
            )?;
        }
        Ok(())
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
        self.store().plans.lock().clear();
        let high = self.creation_time_high()?;
        self.store().clock.lock().observe(high);
        Ok(())
    }

    pub(super) fn validate_physical_schema(
        &self,
        schema: &StoreSchema,
    ) -> Result<(), StorageError> {
        for table in &schema.tables {
            let columns = self.read_doc_columns(&table.name)?;
            for expected in ["id", "identity_key", "creation_time_ms", "data"] {
                if !columns.contains(expected) {
                    return Err(StorageError::IncompatibleStore(format!(
                        "the physical table for {} is missing column {expected}; the store was preserved",
                        table.name
                    )));
                }
            }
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
            if self.read_doc_indexes(table)? != table.physical_indexes() {
                return Err(StorageError::IncompatibleStore(format!(
                    "the physical indexes for {} do not match the active contract; the store was preserved",
                    table.name
                )));
            }
        }
        Ok(())
    }

    fn read_doc_columns(&self, table: &str) -> Result<FxHashSet<String>, StorageError> {
        let mut columns = FxHashSet::default();
        self.driver.run_rows(
            &sql::documents::read_doc_columns(table)?,
            Vec::new(),
            |row| {
                columns.insert(row.text(1)?);
                Ok(())
            },
        )?;
        Ok(columns)
    }

    fn read_doc_indexes(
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
                let name = row.text(1)?.to_ascii_lowercase();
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
                    columns.push(row.text(2)?);
                    Ok(())
                },
            )?;
            indexes.insert(name, columns);
        }
        Ok(indexes)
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
        let key = self.store().commit_seq_high_key();
        self.bootstrap_read(&key)?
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

    pub(super) fn commit_seq_high_raise(&self, value: i64) -> Result<(), StorageError> {
        if value <= 0 {
            return Ok(());
        }
        if value <= self.commit_seq_high_read()?.unwrap_or(0) {
            return Ok(());
        }
        self.write_bootstrap(
            &self.store().commit_seq_high_key(),
            value.to_string().as_bytes(),
        )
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
    ) {
        let key = super::merge_hydrated_field_key(manifest);
        self.store().hydrated_field_staged.lock().push(key.clone());
        self.store()
            .hydrated_field_cache
            .lock()
            .insert(key, doc, bytes);
    }

    pub(super) fn max_creation_time(&self) -> Result<f64, StorageError> {
        let names: Vec<String> = self.store().tables.lock().keys().cloned().collect();
        let mut max = 0.0_f64;
        for name in names {
            debug_assert!(Ident::decode(&name).is_ok());
            let sql = sql::documents::doc_watermark(&name);
            let params = vec![text_value(self.identity_key)];
            let m = self
                .driver
                .run_row(&sql, params, |row| match row.value(0) {
                    Value::Null => Ok(None),
                    _ => row.real(0).map(Some),
                })?;
            if let Some(Some(m)) = m {
                if m > max {
                    max = m;
                }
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
