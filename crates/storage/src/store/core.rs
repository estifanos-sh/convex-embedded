#[cfg(not(target_arch = "wasm32"))]
use super::OwnerLease;
use super::documents::{TableRuntime, Tables};
use super::{
    Arc, Clock, CommitResult, Driver, EmbeddedStore, FxHashMap, Guarded, IDENTITY_STATE_META,
    Ordering, SCHEMA_MANIFEST_KEY, SCHEMA_SIGNATURE_KEY, STORE_META_IDENTITY, StorageError,
    StoreContract, StoreSchema, TableDef, TablePlacement, Txn, Weak,
    contract_matches_current_layout,
};
use crate::keyspace::bootstrap::Layout;
use crate::keyspace::marks::Mark;
use crate::keyspace::table::Table;
use crate::types::IdentityState;

/// docs/spec/storage/end.md, Corrupt: held under the path's lock, so it outlives an ended
/// instance for as long as the core holds it.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Found {
    #[default]
    Sound,
    Corrupt,
    Refused,
}

fn path_lock(path: &str) -> Arc<Guarded<Found>> {
    let key = lock_key(path);
    let mut locks = super::PATH_LOCKS.lock();
    locks.retain(|_, lock| lock.strong_count() > 0);
    if let Some(existing) = locks.get(&key).and_then(Weak::upgrade) {
        return existing;
    }
    let new_lock = Arc::new(Guarded::new(Found::Sound));
    locks.insert(key, Arc::downgrade(&new_lock));
    new_lock
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn lock_key(path: &str) -> String {
    use std::{fs, path::Path};
    let path = Path::new(path);
    if let Ok(canonical) = fs::canonicalize(path) {
        return canonical.to_string_lossy().into_owned();
    }
    if let (Some(parent), Some(file_name)) = (path.parent(), path.file_name())
        && let Ok(parent) = fs::canonicalize(parent)
    {
        return parent.join(file_name).to_string_lossy().into_owned();
    }
    path.to_string_lossy().into_owned()
}

#[cfg(target_arch = "wasm32")]
pub(super) fn lock_key(path: &str) -> String {
    path.to_owned()
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn nested() -> StorageError {
    StorageError::Invariant("a held write ran inside another transaction".to_owned())
}

/// Whether `error` says the store holds what this build cannot read: another layout's bytes,
/// none an engine store holds, or bytes a checksum or structure check refused. The outbox's own
/// refusal is not one: it never reaches the store.
fn unreadable(error: &StorageError) -> bool {
    matches!(
        error,
        StorageError::Layout(_)
            | StorageError::IncompatibleStore(_)
            | StorageError::Engine(lsm::Error::Corrupt { .. })
    )
}

impl EmbeddedStore {
    /// The replica id the store holds in memory for the active partition, which a rotation, a
    /// clear and a partition move each replace as they commit; none until it is first read.
    #[must_use]
    pub fn replica_held(&self) -> Option<[u8; 16]> {
        self.replica_id.read()
    }

    /// Deletes the store at `path`, whatever layout wrote it, so the next open starts empty:
    /// every row, pending write, revision and blob it held. Refused while any store holds the
    /// path open, in this process or another.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn delete(path: &str) -> Result<(), StorageError> {
        let _lease = OwnerLease::try_take(path, &lock_key(path))?;
        let operation_lock = path_lock(path);
        let _guard = operation_lock.lock();
        Driver::delete(path)
    }

    /// Opens the store on `identity_key`'s partition, then moves to the identity cached under
    /// `selector_key` when the store holds one.
    ///
    /// A store this build cannot read (another layout wrote it, or its bytes hold no store) is
    /// emptied and opened afresh: its outbox, which lies outside it in a format no version
    /// changes, keeps every write it had not sent, and the core replays them
    /// (docs/spec/storage/outbox.md, Recovery). An outbox this build cannot read refuses the open
    /// and leaves every byte.
    ///
    /// `key` is the store's key, which seals every byte it writes (docs/spec/storage/cipher.md,
    /// Key): a store another key sealed cannot be read, and is emptied as another layout's is.
    pub fn open(
        path: &str,
        selector_key: &str,
        identity_key: &str,
        seed: [u8; 32],
        key: [u8; 32],
        now: value::Time,
    ) -> Result<Self, StorageError> {
        Self::opened(path, selector_key, identity_key, seed, key, now, false)
    }

    /// [`Self::open`] on a store emptied first, its outbox left, under the one lease the open
    /// takes, so no other open comes between: the core's reopen of a store whose deployment's
    /// state was reset under it, which replays every write it had not sent
    /// (docs/spec/sync/reset.md, Epoch).
    pub fn open_emptied(
        path: &str,
        selector_key: &str,
        identity_key: &str,
        seed: [u8; 32],
        key: [u8; 32],
        now: value::Time,
    ) -> Result<Self, StorageError> {
        Self::opened(path, selector_key, identity_key, seed, key, now, true)
    }

    /// Whether this open emptied the store it found, for the bench.
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn emptied(&self) -> bool {
        self.emptied
    }

    /// The refusal an open of the store at `path` under `key` empties it on, the store left as it
    /// lies, for the bench: none when it opens.
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn refusal(path: &str, key: [u8; 32], seed: [u8; 32]) -> Option<StorageError> {
        Driver::open(path, &lsm::Key::new(key, seed)).err()
    }

    fn opened(
        path: &str,
        selector_key: &str,
        identity_key: &str,
        seed: [u8; 32],
        key: [u8; 32],
        now: value::Time,
        empty: bool,
    ) -> Result<Self, StorageError> {
        let path_key = lock_key(path);
        let operation_lock = path_lock(path);
        #[cfg(not(target_arch = "wasm32"))]
        let owner_lease = OwnerLease::take(path, &path_key)?.map(Arc::new);
        let found = std::mem::take(&mut *operation_lock.lock());
        if found == Found::Refused {
            return Err(StorageError::IncompatibleStore(
                "the store was found corrupt again after an open emptied it".to_owned(),
            ));
        }
        let empty = empty || found == Found::Corrupt;
        if empty {
            let _guard = operation_lock.lock();
            Driver::wipe(path)?;
        }
        let mut wiped = empty;
        // Each attempt seals under fresh nonces: a second one after a wipe draws on.
        let mut salts = value::Entropy::new(seed);
        loop {
            let mut entropy = value::Entropy::new(seed);
            let opened = {
                let _guard = operation_lock.lock();
                Driver::open(path, &lsm::Key::new(key, salts.read()))
            };
            let store = opened.map(|driver| Self {
                lease: Guarded::new(entropy.uuid()),
                session: Guarded::new((entropy.uuid(), 0)),
                peers: Guarded::new(super::session::Peers::Unread),
                custody: Guarded::new(std::collections::BTreeSet::new()),
                landed: Guarded::new(super::session::Landed::default()),
                answered: Guarded::new(Vec::new()),
                rowed: Guarded::new(None),
                written: Guarded::new(None),
                entropy: Guarded::new(entropy),
                driver,
                identity_key: Guarded::new(identity_key.into()),
                selector_key: selector_key.to_owned(),
                commit_seq: Guarded::new(None),
                path_key: path_key.clone(),
                operation_lock: Arc::clone(&operation_lock),
                emptied: wiped,
                #[cfg(not(target_arch = "wasm32"))]
                owner_lease: Guarded::new(owner_lease.clone()),
                tables: Guarded::new(Tables::default()),
                clock: Guarded::new(Clock::new(now)),
                replica_id: Guarded::new(None),
                acks: Guarded::new(Vec::new()),
                fields: Guarded::new(super::fields::Residents::default()),
                held: Guarded::new(super::held::Holds::default()),
                gate: Guarded::new(super::views::gate::Held::default()),
                run: Guarded::new(None),
                closed: super::AtomicBool::new(false),
                loads: super::AtomicU64::new(0),
                met: super::AtomicU64::new(0),
                let_go: super::AtomicU64::new(0),
                flipped: super::AtomicU64::new(0),
                sown: super::AtomicU64::new(0),
                owed: super::AtomicU64::new(0),
                rendered: super::AtomicU64::new(0),
                replayed: super::AtomicU64::new(0),
                retried: super::AtomicU64::new(0),
                walked: super::AtomicU64::new(0),
                #[cfg(feature = "counters")]
                woken: super::AtomicU64::new(0),
                #[cfg(feature = "counters")]
                writers: super::AtomicU64::new(0),
                stages: Guarded::new(super::content::Stages::default()),
                shapes: Guarded::new(FxHashMap::default()),
                barrier: Guarded::new(None),
            });
            match store.and_then(|store| store.admitted(selector_key).map(|()| store)) {
                Err(error) if !wiped && unreadable(&error) => {
                    let _guard = operation_lock.lock();
                    Driver::wipe(path)?;
                    wiped = true;
                }
                opened => return opened,
            }
        }
    }

    /// Checks the layout the store was written under and moves to the identity its selector
    /// caches.
    fn admitted(&self, selector_key: &str) -> Result<(), StorageError> {
        // docs/spec/storage/outbox.md, Batch: every commit rides in the outbox, so it is written
        // in this format before the layout's check commits anything.
        self.driver.outbox_trust()?;
        self.lock().validate_layout()?;
        let bootstrapped = self.layout()? == Layout::Bootstrapped;
        if bootstrapped
            && let Some(state) =
                self.read(|txn| txn.read_meta_for_identity(selector_key, IDENTITY_STATE_META))?
        {
            let state = IdentityState::decode(&state).map_err(|error| {
                StorageError::IncompatibleStore(format!(
                    "the cached identity state is corrupt: {error}"
                ))
            })?;
            self.identity().write(
                &state.identity_key,
                state.identity.as_ref(),
                state.user.as_deref(),
            )?;
        }
        Ok(())
    }

    /// Closes the store to its end: [`Self::close_step`] until it answers closed.
    pub fn close(&self) -> Result<(), StorageError> {
        while !self.close_step()? {}
        Ok(())
    }

    /// One unit of the store's close, answering whether the store has closed. The first unit
    /// captures the log's end as the close target and fences every commit to it, so a later commit
    /// is refused; each after it folds and merges one bounded step toward the target, and the unit
    /// that finishes the engine releases the file lease, so the same path reopens without waiting
    /// for this handle to drop. Terminal for the handle and idempotent after it: an instance a
    /// failed durable sync ended closes without durable work and answers
    /// [`StorageError::Ended`] on this and every later close. A unit that panics ends the instance
    /// as a panicking [`Self::job`] does, answering [`StorageError::Invariant`].
    pub fn close_step(&self) -> Result<bool, StorageError> {
        let txn = self.lock();
        if self.closed.load(Ordering::Acquire) {
            return if txn.driver.ended() {
                Err(StorageError::Ended)
            } else {
                Ok(true)
            };
        }
        let durable = !self.path_key.starts_with(":memory:");
        let step = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            // docs/spec/storage/durability.md, Marker: the close's fence syncs the commit that
            // clears it, taken before the first unit fences every commit to its target.
            if durable && txn.driver.committing() {
                txn.atomic(|| txn.replica_disarm())?;
            }
            txn.driver.close_step(durable)
        }))
        .unwrap_or_else(|panic| Err(self.panicked(&*panic)));
        if !matches!(step, Ok(false)) {
            self.closed.store(true, Ordering::Release);
            // Released while the lease still holds the path, so no instance opened after this
            // close has a commit sequence to lose.
            self.release();
            drop(txn);
            if self.driver.corrupt() {
                *self.operation_lock.lock() = if self.emptied {
                    Found::Refused
                } else {
                    Found::Corrupt
                };
            }
            #[cfg(not(target_arch = "wasm32"))]
            drop(self.owner_lease.lock().take());
        }
        step
    }

    /// Lets the path's lease go with the instance left open, so its process holds no lock while
    /// suspended (docs/spec/storage/owner.yaml, Suspended). Its host runs nothing on the store
    /// until [`Self::resume`].
    #[cfg(not(target_arch = "wasm32"))]
    pub fn suspend(&self) -> Result<(), StorageError> {
        let _txn = self.lock();
        self.owner_lease
            .lock()
            .as_ref()
            .map_or(Ok(()), |lease| lease.suspend())
    }

    /// Takes the path's lease again, waiting for whoever holds it. An instance whose lease another
    /// open took meanwhile ends, since what it holds in memory may no longer be what the path
    /// holds, and the core's reopen reads the path again (docs/spec/storage/end.md, Reopen).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn resume(&self) -> Result<(), StorageError> {
        let _txn = self.lock();
        let kept = self
            .owner_lease
            .lock()
            .as_ref()
            .map_or(Ok(true), |lease| lease.resume())?;
        if !kept {
            self.driver.end();
        }
        Ok(())
    }

    /// Lets go of everything a closed store keeps in memory: no call after close reads it, and a
    /// handle may outlive its close for as long as its owner keeps it.
    fn release(&self) {
        self.tables.write(Tables::default());
        self.acks.lock().clear();
        self.commit_seq.write(None);
    }

    /// Runs one store job. A job that panics ends the instance, since the state it left half
    /// written cannot be trusted, and answers [`StorageError::Invariant`] naming the panic; an
    /// ended instance runs no job and answers [`StorageError::Ended`] until its owner reopens.
    ///
    /// Only an unwinding artifact catches here: where a panic aborts (the browser module), it
    /// traps, and the host that owns the instance answers in its place.
    /// Whether the instance ended: a durable sync failed, a job panicked or the store was found
    /// corrupt, and every later job answers `EMBEDDED_STORE_ENDED` until its owner reopens the
    /// path.
    #[must_use]
    pub fn ended(&self) -> bool {
        self.driver.ended()
    }

    /// Whether the instance ended because the engine found its bytes corrupt (docs/spec/storage/end.md,
    /// Corrupt).
    #[must_use]
    pub fn corrupt(&self) -> bool {
        self.driver.corrupt()
    }

    /// Ends the instance as the engine's finding its bytes corrupt does, which the corrupt gates
    /// drive the core's reopen with.
    #[cfg(feature = "counters")]
    pub fn corrupted(&self) {
        drop(self.driver.failed(lsm::Error::Corrupt {
            what: "segment block",
            detail: "the corrupt gate flipped it".to_owned(),
        }));
    }

    /// Ends the instance as a failed durable sync does (docs/spec/storage/end.md, Sync), which
    /// the reopen gates drive the core's reopen with.
    #[cfg(feature = "counters")]
    pub fn unsynced(&self) {
        drop(self.driver.failed(lsm::Error::Indeterminate));
    }

    pub fn job(&self, work: &mut dyn FnMut(&Self)) -> Result<(), StorageError> {
        if self.driver.ended() {
            return Err(StorageError::Ended);
        }
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            work(self);
        }))
        .map_err(|panic| self.panicked(&*panic))
    }

    /// Ends the instance after a store job panicked, answering what broke.
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub fn panicked(&self, panic: &(dyn std::any::Any + Send)) -> StorageError {
        self.driver.end();
        let message = crate::panic_message(panic).unwrap_or("a panic without a message");
        StorageError::Invariant(format!("a store job panicked: {message}"))
    }

    pub(super) fn layout(&self) -> Result<Layout, StorageError> {
        self.driver.keys(&mut |keys| keys.layout())
    }

    pub(super) fn observe_commit_seq(&self, commit_seq: i64) {
        let mut held = self.commit_seq.lock();
        *held = Some(held.map_or(commit_seq, |held| held.max(commit_seq)));
    }

    pub(super) fn observe_commit_results(&self, commits: &[CommitResult]) {
        if let Some(max_seq) = commits.iter().map(|commit| commit.commit_seq).max() {
            self.observe_commit_seq(max_seq);
        }
    }

    /// Forget what the store holds in memory about one identity partition's fields, held fields
    /// among them (docs/spec/sync/auth/partitions.yaml, Clear). Their keys name a field by its
    /// local row id and version alone, which another partition, or the same one after a reset, can
    /// hold for other content.
    /// A move or a reset of the partition ends this stay in it: what the stay holds leased is
    /// left as a crash leaves it, for the next stay's claim.
    pub(super) fn partition_forget(&self) {
        self.fields.lock().forget();
        self.held.lock().forget();
        *self.landed.lock() = super::session::Landed::default();
        self.peers.write(super::session::Peers::Unread);
        self.rowed.write(None);
        self.written.write(None);
        self.lease.write(self.entropy.lock().uuid());
    }

    /// The owner a lease taken now is held by.
    pub(super) fn owner(&self) -> [u8; 16] {
        self.lease.read()
    }

    pub(super) fn reset_commit_seq_cache(&self, max_seq: i64) {
        self.commit_seq.write(Some(max_seq));
    }

    pub(super) fn def(&self, table: &str) -> Result<Arc<TableDef>, StorageError> {
        self.tables
            .lock()
            .def(table)
            .ok_or_else(|| StorageError::InvalidIdent(table.to_owned()))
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

    /// The id a page names `data`'s shape by, which this instance keeps for as long as it lives:
    /// a reader asks for a shape's names after the page that named it, whatever the schema has
    /// moved to since.
    pub(super) fn shape_id(&self, data: &crate::data::Data) -> u32 {
        self.shapes.lock().entry(data.id()).or_insert_with(|| {
            data.shape()
                .names()
                .iter()
                .map(|name| (**name).to_owned())
                .collect()
        });
        data.id()
    }

    /// The names of the shape a page named by `id`.
    pub(super) fn shape_names(&self, id: u32) -> Result<Arc<[String]>, StorageError> {
        if id == 0 {
            return Ok(Arc::default());
        }
        self.shapes
            .lock()
            .get(&id)
            .map(Arc::clone)
            .ok_or_else(|| StorageError::Invariant(format!("no page named the shape {id}")))
    }

    /// The definition of `table`, as the active schema declares it.
    pub fn table(&self, table: &str) -> Result<Arc<crate::types::TableDef>, StorageError> {
        self.def(table)
    }

    /// Where `table`'s document types an id, as its schema declares it.
    pub fn walk(&self, table: &str) -> Result<Option<Arc<super::walk::Walk>>, StorageError> {
        self.runtime(table)
            .map(|runtime| runtime.walk.as_ref().map(Arc::clone))
    }

    /// docs/spec/fields/lineage.yaml, Filed: whether a collaborative value may name a row of
    /// `table`, so the deployment files the lineage of each row a replay inserts into it; a table
    /// the schema does not declare (a system one) is never named.
    ///
    /// # Errors
    /// A collaborative table whose declared validator does not parse.
    pub fn named(&self, table: &str) -> Result<bool, StorageError> {
        self.tables.lock().named(table)
    }

    /// Every table's definition, in ascending order of name.
    #[must_use]
    pub fn tables(&self) -> Vec<Arc<crate::types::TableDef>> {
        let mut defs: Vec<Arc<crate::types::TableDef>> = self.tables.lock().defs().collect();
        defs.sort_by(|a, b| a.name.cmp(&b.name));
        defs
    }

    /// The runtime of `table`, built at its first touch (docs/spec/runtime/handlers.yaml, Touched).
    pub(super) fn runtime(&self, table: &str) -> Result<Arc<TableRuntime>, StorageError> {
        self.tables
            .lock()
            .runtime(table)?
            .ok_or_else(|| StorageError::InvalidIdent(table.to_owned()))
    }
}

impl Txn<'_> {
    /// Refuses a store whose bootstrap layout is missing, corrupt, or not the current one, and
    /// activates its generation on the driver otherwise.
    fn validate_layout(&self) -> Result<(), StorageError> {
        let layout = self.store().layout()?;
        if layout == Layout::Empty {
            return Ok(());
        }
        if layout != Layout::Bootstrapped {
            return Err(StorageError::Layout(
                "the store has no current bootstrap layout".to_owned(),
            ));
        }
        self.active_contract()?;
        self.driver.generation_write(self.active_generation()?);
        self.driver.laid();
        Ok(())
    }

    /// The active contract, refused unless it names the current exact physical layout.
    pub(super) fn active_contract(&self) -> Result<StoreContract, StorageError> {
        let active = self
            .bootstrap_contract_read(crate::keyspace::bootstrap::ACTIVE_CONTRACT_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "bootstrap has no active contract; the store is not set up yet, or its bootstrap was lost and the store was preserved".to_owned(),
                )
            })?;
        if !contract_matches_current_layout(&active) {
            return Err(StorageError::Layout(
                "the active contract does not match the current exact physical layout; the store was preserved"
                    .to_owned(),
            ));
        }
        Ok(active)
    }

    pub(super) fn active_generation(&self) -> Result<i64, StorageError> {
        self.bootstrap_i64_read(crate::keyspace::bootstrap::ACTIVE_GENERATION_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "bootstrap has no active generation; the store was preserved".to_owned(),
                )
            })
    }

    pub(super) fn stored_schema_manifest(&self) -> Result<Option<StoreSchema>, StorageError> {
        self.read_meta(SCHEMA_MANIFEST_KEY)?
            .map(|manifest| {
                StoreSchema::read(&manifest).map_err(|error| {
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
        schema_manifest: &[u8],
    ) -> Result<(), StorageError> {
        let previous_generation = self.driver.generation();
        self.driver.begin_setup()?;
        let written = (|| -> Result<(), StorageError> {
            self.driver.keys(&mut |keys| {
                keys.documents_drop_all();
                keys.tables_drop_all();
                Ok(())
            })?;
            self.write_bootstrap(
                crate::keyspace::bootstrap::NEXT_GENERATION_KEY,
                &crate::keyspace::bootstrap::number(2),
            )?;
            self.driver.generation_write(1);
            self.write_meta(SCHEMA_SIGNATURE_KEY, schema_signature.as_bytes())?;
            self.write_meta(SCHEMA_MANIFEST_KEY, schema_manifest)?;
            self.write_bootstrap(
                crate::keyspace::bootstrap::ACTIVE_GENERATION_KEY,
                &crate::keyspace::bootstrap::number(1),
            )?;
            self.write_bootstrap(
                crate::keyspace::bootstrap::LEADER_FENCE_KEY,
                &crate::keyspace::bootstrap::number(0),
            )?;
            let contract = StoreContract::for_schema(schema).encode();
            self.write_bootstrap(crate::keyspace::bootstrap::ACTIVE_CONTRACT_KEY, &contract)?;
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
        self.fields_forget();
        self.store().reset_commit_seq_cache(0);
        Ok(())
    }

    pub(super) fn write_bootstrap(&self, key: &str, value: &[u8]) -> Result<(), StorageError> {
        self.driver.keys(&mut |keys| {
            keys.bootstrap_write(key, value);
            Ok(())
        })
    }

    pub(super) fn bootstrap_delete(&self, key: &str) -> Result<(), StorageError> {
        self.driver.keys(&mut |keys| {
            keys.bootstrap_delete(key);
            Ok(())
        })
    }

    pub(super) fn leader_fence_read(&self) -> Result<i64, StorageError> {
        let bytes = self
            .bootstrap_read(crate::keyspace::bootstrap::LEADER_FENCE_KEY)?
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
        self.driver.keys(&mut |keys| keys.bootstrap_read(key))
    }

    pub(super) fn bootstrap_kept(&self, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        self.driver.keys(&mut |keys| keys.bootstrap_kept(key))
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
                StoreContract::decode(&bytes).map_err(|error| {
                    StorageError::IncompatibleStore(format!(
                        "bootstrap {key} contract is corrupt: {error}"
                    ))
                })
            })
            .transpose()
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
        if self.depth.get() > 0 || self.pinned() {
            return write();
        }
        self.transact(write, |_| true)
    }

    /// docs/spec/sync/pages.yaml, Untaken: one transaction of its own, each entry's pages a
    /// [`Self::unit`] of it.
    pub(super) fn whole<T>(
        &self,
        write: impl FnOnce() -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        if self.depth.get() > 0 || self.pinned() {
            return Err(nested());
        }
        self.transact(write, |_| true)
    }

    fn transact<T>(
        &self,
        write: impl FnOnce() -> Result<T, StorageError>,
        lands: fn(&T) -> bool,
    ) -> Result<T, StorageError> {
        self.transaction_begin()?;
        self.depth.set(1);
        let written = write();
        self.depth.set(0);
        let failed = match written {
            Ok(value) if lands(&value) => match self.transaction_commit() {
                Ok(()) => {
                    #[cfg(feature = "counters")]
                    crate::COMMITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    return Ok(value);
                }
                Err(error) => Err(error),
            },
            written => written,
        };
        let rolled = self.rollback();
        self.rolled_back();
        match failed {
            Ok(value) => rolled.map(|()| value),
            Err(error) => Err(error.with_rollback(rolled)),
        }
    }

    /// A failed WAL append may already have rolled the explicit transaction back inside the engine.
    pub(super) fn rollback(&self) -> Result<(), StorageError> {
        if self.driver.transaction_active() {
            self.driver.rollback()
        } else {
            Ok(())
        }
    }

    /// Drop what a rolled-back transaction primed: the fields it cached at versions that never
    /// became durable, and what it moved of the held fields (docs/spec/storage/durability.md,
    /// Cached).
    pub(super) fn rolled_back(&self) {
        self.fields_forget();
        self.store().held.lock().undo(None);
    }

    pub(super) fn reset_candidate_projection(
        &self,
        schema: &StoreSchema,
        generation: i64,
    ) -> Result<(), StorageError> {
        self.driver.keys(&mut |keys| {
            // The copy wrote the replicas, the tables a candidate carries, the field store's
            // unsent records among them, which no other copy holds, and the page records holding
            // the ordinals of the subscriptions it carries.
            let mut kept = vec![Table::Replicas, Table::RemoteHeldPages];
            kept.extend(Table::CARRIED);
            keys.tables_drop_except(generation, &kept);
            keys.documents_drop_generation(generation);
            Ok(())
        })?;
        self.write_meta(SCHEMA_SIGNATURE_KEY, schema.hash.as_bytes())?;
        self.write_meta(SCHEMA_MANIFEST_KEY, &schema.encode())?;
        self.write_bootstrap(
            crate::keyspace::bootstrap::CANDIDATE_MATERIALIZE_STATE_KEY,
            crate::keyspace::bootstrap::MaterializeState::Pending.bytes(),
        )?;
        self.bootstrap_delete(crate::keyspace::bootstrap::CANDIDATE_MATERIALIZE_CURSOR_KEY)?;
        self.bootstrap_delete(crate::keyspace::bootstrap::CANDIDATE_CHECK_CURSOR_KEY)
    }

    pub(super) fn activate_schema(&self, schema: &StoreSchema) -> Result<(), StorageError> {
        self.activate_tables(Tables::new(schema))
    }

    pub(super) fn activate_tables(&self, tables: Tables) -> Result<(), StorageError> {
        self.store().reset_commit_seq_cache(self.commit_seq_high()?);
        self.store().tables.write(tables);
        let high = self.creation_time_high()?;
        Self::seed(&mut self.store().clock.lock(), high);
        Ok(())
    }

    pub(super) fn read_meta(&self, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        self.read_meta_for_identity(STORE_META_IDENTITY, key)
    }

    pub(super) fn read_meta_for_identity(
        &self,
        identity_key: &str,
        key: &str,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        self.driver
            .keys(&mut |keys| keys.meta_read(identity_key, key))
    }

    pub(super) fn meta_kept(&self, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        self.driver
            .keys(&mut |keys| keys.meta_kept(STORE_META_IDENTITY, key))
    }

    pub(super) fn write_meta(&self, key: &str, value: &[u8]) -> Result<(), StorageError> {
        self.write_meta_for_identity(STORE_META_IDENTITY, key, value)
    }

    pub(super) fn write_meta_for_identity(
        &self,
        identity_key: &str,
        key: &str,
        value: &[u8],
    ) -> Result<(), StorageError> {
        self.driver.keys(&mut |keys| {
            keys.meta_write(identity_key, key, value)?;
            Ok(())
        })
    }

    pub(super) fn creation_time_floor_read(&self) -> Result<Option<f64>, StorageError> {
        let identity = self.identity_key.read();
        Ok(self
            .driver
            .keys(&mut |keys| keys.mark_read(Mark::CreationTimeFloor, &identity))?
            .map(f64::from_bits))
    }

    /// Writes `value` as the creation-time floor, which only ever rises: the clock or a scan of
    /// every row hands it a value past the one the floor holds.
    pub(super) fn creation_time_floor_raise(&self, value: f64) -> Result<(), StorageError> {
        if !value.is_finite() || value <= 0.0 {
            return Ok(());
        }
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.mark_write(Mark::CreationTimeFloor, &identity, value.to_bits()))
    }

    pub(super) fn creation_time_note(&self, value: f64) {
        if !value.is_finite() {
            return;
        }
        self.driver.creation_time_note(value);
    }

    /// Seeds the clock with `high`, which the creation-time floor already holds durably, so the
    /// next commit does not write it again.
    pub(super) fn seed(clock: &mut Clock, high: f64) {
        clock.observe(high);
        clock.mark(high);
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
            .keys(&mut |keys| keys.mark_read(Mark::CommitSeq, &identity))?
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
        // Each commit reserves a sequence past every one reserved before, from a high that starts
        // at the mark or the queue's last push, so a raise always rises.
        let identity = self.store().identity_key.read();
        self.driver
            .keys(&mut |keys| keys.mark_write(Mark::CommitSeq, &identity, value))
    }

    pub(super) fn commit_seq_high_delete(&self) -> Result<(), StorageError> {
        let identity = self.store().identity_key.read();
        self.driver.keys(&mut |keys| {
            keys.mark_delete(Mark::CommitSeq, &identity)?;
            Ok(())
        })
    }

    pub(super) fn commit_seq_note(&self, value: i64) {
        self.driver.commit_seq_note(value);
    }

    /// The highest commit sequence the identity reserved: its mark, or its queue's last push
    /// past it, which a commit that queued that push left in place of the mark.
    pub(super) fn commit_seq_high(&self) -> Result<i64, StorageError> {
        let queued = self.max_commit_seq()?;
        Ok(self
            .commit_seq_high_read()?
            .map_or(queued, |high| high.max(queued)))
    }

    pub(super) fn max_commit_seq(&self) -> Result<i64, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.remote_seq_high(&identity))
    }

    pub(super) fn transaction_begin(&self) -> Result<(), StorageError> {
        self.driver.begin()?;
        self.store().held.lock().begin();
        Ok(())
    }

    pub(super) fn transaction_commit(&self) -> Result<(), StorageError> {
        let (creation_time, commit_seq, queued) = self.driver.pending();
        // A transaction reads the clock once and steps each later insert past that reading. The
        // floor keeps the clock's reach durably, so a reopened store's clock starts past it.
        let unmarked = {
            let mut clock = self.store().clock.lock();
            clock.observe(creation_time);
            clock.unmarked()
        };
        if let Some(reading) = unmarked {
            self.creation_time_floor_raise(reading)?;
        }
        if queued != commit_seq {
            self.commit_seq_high_raise(commit_seq)?;
        }
        self.driver.commit()?;
        self.store().held.lock().committed();
        if let Some(reading) = unmarked {
            self.store().clock.lock().mark(reading);
        }
        Ok(())
    }

    pub(super) fn max_creation_time(&self) -> Result<f64, StorageError> {
        let tables: Vec<Arc<TableDef>> = self.store().tables.lock().defs().collect();
        let identity = self.store().identity_key.read();
        let mut max = 0.0_f64;
        for table in tables {
            let high = self
                .driver
                .keys(&mut |keys| keys.documents_watermark(&table.name, &identity))?;
            if let Some(high) = high {
                max = max.max(high);
            }
        }
        Ok(max)
    }

    /// The step the engine's maintenance handed out for the commits so far: its budget in frames
    /// the host runs next, or 0. Left for a host that takes it with `due`.
    pub(super) fn maintenance_owed(&self) -> u64 {
        self.driver.owed()
    }

    pub(super) fn reserve_commit_seq(&self) -> Result<i64, StorageError> {
        let held = self.store().commit_seq.read();
        let next = match held {
            Some(held) => held + 1,
            None => self.commit_seq_high()? + 1,
        };
        self.store().commit_seq.write(Some(next));
        self.commit_seq_note(next);
        Ok(next)
    }
}
