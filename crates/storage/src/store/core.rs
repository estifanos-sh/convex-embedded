#[cfg(not(target_arch = "wasm32"))]
use super::OwnerLease;
use super::documents::{TableRuntime, Tables};
use super::{
    Arc, Clock, CommitResult, Driver, EmbeddedStore, FxHashMap, Guarded, IDENTITY_STATE_META,
    SCHEMA_MANIFEST_KEY, SCHEMA_SIGNATURE_KEY, STORE_META_IDENTITY, Sent, StorageError,
    StoreContract, StoreSchema, TableDef, TablePlacement, Txn, Weak,
    contract_matches_current_layout,
};
use crate::driver::{End, Life};
use crate::keyspace::bootstrap::Layout;
use crate::keyspace::marks::Mark;
use crate::keyspace::table::Table;
use crate::types::IdentityState;

/// docs/spec/storage/end.md, Corrupt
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

fn unreadable(error: &StorageError) -> bool {
    matches!(
        error,
        StorageError::Layout(_)
            | StorageError::IncompatibleStore(_)
            | StorageError::Engine(lsm::Error::Corrupt { .. })
    )
}

impl EmbeddedStore {
    #[must_use]
    pub fn replica_held(&self) -> Option<crate::Replica> {
        self.replica_id.read()
    }

    pub fn delete(path: &str) -> Result<(), StorageError> {
        #[cfg(not(target_arch = "wasm32"))]
        let _lease = OwnerLease::try_take(path, &lock_key(path))?;
        let operation_lock = path_lock(path);
        let _guard = operation_lock.lock();
        Driver::delete(path)
    }

    /// docs/spec/storage/outbox.md, Recovery; docs/spec/storage/cipher.md, Key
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

    /// docs/spec/sync/reset.md, Epoch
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

    /// docs/spec/storage/outbox.md, Recovery
    #[must_use]
    pub const fn emptied(&self) -> bool {
        self.emptied.is_some()
    }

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
        let mut emptied = None;
        if empty {
            let _guard = operation_lock.lock();
            let carried = Driver::open(path, &lsm::Key::new(key, value::Entropy::new(seed).read()))
                .map_or_default(|driver| Self::counted(&driver));
            Driver::wipe(path)?;
            emptied = Some(carried);
        }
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
                rowed: Guarded::new(None),
                entropy: Guarded::new(entropy),
                driver,
                identity_key: Guarded::new(identity_key.into()),
                selector_key: selector_key.to_owned(),
                commit_seq: Guarded::new(None),
                path_key: path_key.clone(),
                operation_lock: Arc::clone(&operation_lock),
                emptied,
                #[cfg(not(target_arch = "wasm32"))]
                owner_lease: Guarded::new(owner_lease.clone()),
                tables: Guarded::new(Tables::default()),
                clock: Guarded::new(Clock::new(now)),
                replica_id: Guarded::new(None),
                acks: Guarded::new(Vec::new()),
                fields: Guarded::new(super::fields::Residents::default()),
                rooms: Guarded::new(super::order::Orders::default()),
                held: Guarded::new(super::held::Holds::default()),
                run: Guarded::new(None),
                spare: Guarded::new(super::run::Spare::default()),
                names: Guarded::new(value::Names::default()),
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
                writers: super::AtomicU64::new(0),
                stages: Guarded::new(super::content::Stages::default()),
                shapes: Guarded::new(FxHashMap::default()),
                barrier: Guarded::new(None),
            });
            let (error, carried) = match store {
                Ok(store) => match store.admitted(selector_key) {
                    Ok(()) => return Ok(store),
                    Err(error) => (error, Self::counted(&store.driver)),
                },
                Err(error) => (error, Sent::default()),
            };
            if emptied.is_some() || !unreadable(&error) {
                return Err(error);
            }
            let _guard = operation_lock.lock();
            Driver::wipe(path)?;
            emptied = Some(carried);
        }
    }

    /// docs/spec/storage/durability.md, Marker
    fn counted(driver: &Driver) -> Sent {
        driver
            .keys(&mut |keys| {
                Ok(Sent {
                    sends: keys.sends().unwrap_or(0),
                    lift: keys.lift().unwrap_or(0),
                })
            })
            .unwrap_or_default()
    }

    fn admitted(&self, selector_key: &str) -> Result<(), StorageError> {
        // docs/spec/storage/outbox.md, Batch
        self.driver.outbox_trust()?;
        self.lock().validate_layout()?;
        let bootstrapped = self.layout()? == Layout::Bootstrapped;
        if bootstrapped
            && let Some(state) =
                self.read(|txn| txn.read_meta_for_identity(selector_key, IDENTITY_STATE_META))?
        {
            let state = IdentityState::decode(&state)
                .map_err(|error| StorageError::corrupt("identity state", error.to_string()))?;
            super::views::identity::Identity { store: self }.write(
                &state.identity_key,
                state.identity.as_ref(),
                state.user.as_deref(),
            )?;
        }
        Ok(())
    }

    pub fn close(&self) -> Result<(), StorageError> {
        while !self.close_step()? {}
        Ok(())
    }

    /// docs/spec/storage/durability.md, Asked
    #[must_use]
    pub fn fence_hand(&self) -> Option<crate::Fence> {
        self.driver.fence_hand()
    }

    /// docs/spec/storage/durability.md, Asked; docs/spec/storage/maintenance.md, Called
    pub fn fence_take(&self) -> Result<bool, StorageError> {
        self.driver.fence_take()
    }

    /// docs/spec/storage/durability.md, Asked
    #[must_use]
    pub fn fences(&self) -> u64 {
        self.driver.fences()
    }

    pub fn close_step(&self) -> Result<bool, StorageError> {
        let txn = self.lock();
        match self.driver.life() {
            Life::Closed => return Ok(true),
            Life::Freed(_) => return Err(StorageError::Ended),
            Life::Unset | Life::Setup | Life::Laid | Life::Fenced | Life::Ended(_) => {}
        }
        let durable = !self.path_key.starts_with(":memory:");
        let step = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if durable {
                txn.driver.hold_close();
            }
            // docs/spec/storage/durability.md, Marker
            let disarmed = if durable && txn.driver.committing() {
                txn.atomic(|| txn.replica_disarm()).map(|_| ())
            } else {
                Ok(())
            };
            let closed = txn.driver.close_step(durable);
            disarmed.and(closed)
        }))
        .unwrap_or_else(|panic| Err(self.panicked(&*panic)));
        let end = match self.driver.life() {
            Life::Ended(end) => Some(end),
            Life::Closed => None,
            Life::Unset | Life::Setup | Life::Laid | Life::Fenced | Life::Freed(_) => return step,
        };
        self.release();
        drop(txn);
        if end == Some(End::Corrupt) {
            *self.operation_lock.lock() = if self.emptied.is_some() {
                Found::Refused
            } else {
                Found::Corrupt
            };
        }
        if end.is_some() {
            self.driver.free();
        }
        #[cfg(not(target_arch = "wasm32"))]
        drop(self.owner_lease.lock().take());
        step
    }

    /// docs/spec/storage/owner.yaml, Suspended
    #[cfg(not(target_arch = "wasm32"))]
    pub fn suspend(&self) -> Result<(), StorageError> {
        let _txn = self.lock();
        self.owner_lease
            .lock()
            .as_ref()
            .map_or(Ok(()), |lease| lease.suspend())
    }

    /// docs/spec/storage/arenas.md, Returned
    pub fn uncache(&self) {
        self.driver.uncache();
    }

    /// docs/spec/search/vector.yaml, Pressure
    pub fn pressed(&self) {
        self.driver.vectors().lock().release();
    }

    /// docs/spec/search/vector.yaml, Resident
    #[cfg(feature = "counters")]
    pub fn resident_vectors(&self) -> usize {
        self.driver.vectors().lock().bytes()
    }

    /// docs/spec/storage/end.md, Reopen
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

    fn release(&self) {
        self.tables.write(Tables::default());
        self.acks.lock().clear();
        self.commit_seq.write(None);
    }

    #[must_use]
    pub fn ended(&self) -> bool {
        self.driver.ended()
    }

    /// docs/spec/storage/end.md, Corrupt
    #[must_use]
    pub fn corrupt(&self) -> bool {
        self.driver.corrupt()
    }

    #[cfg(feature = "counters")]
    pub fn corrupted(&self) {
        drop(self.driver.failed(lsm::Error::Corrupt {
            what: "segment block",
            detail: "the corrupt gate flipped it".to_owned(),
        }));
    }

    /// docs/spec/storage/end.md, Corrupt
    #[cfg(feature = "counters")]
    pub fn remade(
        &self,
        table: &str,
        id: &str,
        edit: &mut dyn FnMut(Option<Vec<u8>>) -> Option<Vec<u8>>,
    ) -> Result<(), StorageError> {
        let txn = self.lock();
        let table = txn.store().runtime(table)?;
        txn.documents(&table, |documents| documents.remake(id, edit))
    }

    /// docs/spec/storage/end.md, Corrupt
    #[cfg(feature = "counters")]
    pub fn unheaded(&self, table: &str, index: &str) -> Result<(), StorageError> {
        let txn = self.lock();
        let table = txn.store().runtime(table)?;
        txn.documents(&table, |documents| {
            documents.search(index, &mut |search| {
                if let Some(search) = search {
                    search.unhead();
                }
                Ok(())
            })
        })
    }

    /// docs/spec/storage/end.md, Corrupt
    #[cfg(feature = "counters")]
    pub fn unrun(&self, content: u64) -> Result<(), StorageError> {
        let txn = self.lock();
        txn.driver.keys(&mut |keys| {
            if let Some(mut body) = keys.body_read(content)? {
                body.size += crate::arena::CHUNK as u64;
                keys.body_write(content, &body);
            }
            Ok(())
        })
    }

    /// docs/spec/storage/end.md, Corrupt
    #[cfg(feature = "counters")]
    pub fn unsnapshotted(&self, table: &str, id: &str) -> Result<(), StorageError> {
        let txn = self.lock();
        let identity = txn.identity_key.read();
        let state = crate::types::RevState {
            key: crate::types::RevKey {
                rev_id: "main".to_owned(),
                row: crate::types::RowKey {
                    table: table.to_owned(),
                    document_id: id.to_owned(),
                },
            },
            snapshot: value::Value::Int64(3).encode(),
            lifecycle: crate::types::RevLifecycle::Current,
            updated_time: 0,
        };
        txn.driver
            .keys(&mut |keys| keys.rev_write(&identity, &state, 0))
    }

    /// docs/spec/storage/outbox.md, Recovery
    #[cfg(feature = "counters")]
    pub fn unlaid(&self) -> Result<(), StorageError> {
        let txn = self.lock();
        txn.atomic(|| txn.bootstrap_delete(crate::keyspace::bootstrap::ACTIVE_CONTRACT_KEY))
    }

    /// docs/spec/storage/layout.md, Emptied
    #[cfg(feature = "counters")]
    pub fn relaid(&self) -> Result<(), StorageError> {
        let txn = self.lock();
        let contract = StoreContract {
            generation_layout_hash: "0".repeat(64),
            origin_writer_hash: "0".repeat(64),
            ..txn.active_contract()?
        };
        txn.atomic(|| {
            txn.write_bootstrap(
                crate::keyspace::bootstrap::ACTIVE_CONTRACT_KEY,
                &contract.encode(),
            )
        })
    }

    /// docs/spec/sync/sealer.yaml, Stood
    #[cfg(feature = "counters")]
    pub fn unpinned(&self) -> Result<(), StorageError> {
        let txn = self.lock();
        let identity = txn.identity_key.read();
        txn.driver.keys(&mut |keys| {
            keys.keyrings_unpin(&identity);
            Ok(())
        })
    }

    /// docs/spec/storage/outbox.md, Rot
    #[cfg(feature = "counters")]
    pub fn rotted(&self) -> Result<bool, StorageError> {
        self.lock()
            .driver
            .outbox_read(&mut crate::outbox::Outbox::rot_base)
    }

    /// docs/spec/storage/outbox.md, Live
    #[cfg(feature = "counters")]
    pub fn live(&self) -> Result<usize, StorageError> {
        self.lock()
            .driver
            .outbox_read(&mut crate::outbox::Outbox::live)
    }

    /// docs/spec/storage/end.md, Corrupt
    #[cfg(feature = "counters")]
    pub fn unnumbered(&self, sends: &[u8]) -> Result<(), StorageError> {
        let txn = self.lock();
        txn.driver.keys(&mut |keys| {
            keys.bootstrap_write(crate::keyspace::bootstrap::SENT_KEY, sends);
            Ok(())
        })
    }

    /// docs/spec/storage/end.md, Corrupt
    #[cfg(feature = "counters")]
    pub fn unclocked(&self, table: &str, id: &str) -> Result<bool, StorageError> {
        let txn = self.lock();
        let identity = txn.identity_key.read();
        txn.driver
            .keys(&mut |keys| keys.projection_unclock(&identity, table, id))
    }

    /// docs/spec/storage/end.md, Corrupt
    #[cfg(feature = "counters")]
    pub fn uncounted(&self) -> Result<(), StorageError> {
        let txn = self.lock();
        let identity = txn.identity_key.read();
        txn.driver.keys(&mut |keys| keys.uncount(&identity))
    }

    /// docs/spec/storage/end.md, Corrupt
    #[cfg(feature = "counters")]
    pub fn unframed(
        &self,
        room: &str,
        mutation_id: &[u8],
        header: &[u8],
    ) -> Result<(), StorageError> {
        let txn = self.lock();
        txn.atomic(|| {
            txn.queued_framed_put(
                mutation_id,
                vec![crate::room::Pushed {
                    room: room.to_owned(),
                    header: header.to_vec(),
                    signature: [0; 64],
                    claims: Vec::new(),
                }],
            )
        })
    }

    /// docs/spec/storage/end.md, Corrupt
    #[cfg(feature = "counters")]
    pub fn misroomed(&self, room: &str, mutation_id: &[u8]) -> Result<(), StorageError> {
        let txn = self.lock();
        txn.atomic(|| {
            txn.origin_record_put(
                &crate::keyspace::origin::framed_key(room, mutation_id),
                &crate::types::Origin::PushFrames(vec![crate::room::Pushed {
                    room: format!("{room}-elsewhere"),
                    header: Vec::new(),
                    signature: [0; 64],
                    claims: Vec::new(),
                }]),
            )
        })
    }

    /// docs/spec/storage/end.md, Corrupt
    #[cfg(feature = "counters")]
    pub fn unroomed(&self, room: &str, mutation_id: &[u8]) -> Result<(), StorageError> {
        let txn = self.lock();
        txn.atomic(|| {
            txn.origin_record_put(
                mutation_id,
                &crate::types::Origin::PushRooms(vec![room.to_owned()]),
            )
        })
    }

    /// docs/spec/storage/end.md, Corrupt
    #[cfg(feature = "counters")]
    pub fn unreplicated(&self) -> Result<(), StorageError> {
        let txn = self.lock();
        let identity = txn.identity_key.read();
        txn.driver.keys(&mut |keys| {
            let key = keys.scoped(Table::Replicas, &identity)?;
            keys.write(key, b"x".to_vec());
            Ok(())
        })
    }

    /// docs/spec/storage/end.md, Corrupt
    #[cfg(feature = "counters")]
    pub fn unidentified(&self) -> Result<(), StorageError> {
        let txn = self.lock();
        txn.write_meta_for_identity(&self.selector_key, IDENTITY_STATE_META, b"x")
    }

    /// docs/spec/storage/end.md, Corrupt
    #[cfg(feature = "counters")]
    pub fn misidentified(&self) -> Result<(), StorageError> {
        let txn = self.lock();
        let state = IdentityState {
            identity_key: format!("{}-other", txn.identity_key.read()),
            identity: None,
            user: None,
        };
        txn.write_meta_for_identity(&self.selector_key, IDENTITY_STATE_META, &state.encode())
    }

    /// docs/spec/storage/end.md, Corrupt
    #[cfg(feature = "counters")]
    pub fn unenveloped(&self, mutation_id: &str) -> Result<(), StorageError> {
        let txn = self.lock();
        txn.origin_put(
            crate::types::OriginKind::PushEnvelope,
            mutation_id.as_bytes(),
            &|record| {
                record.written(&|out| {
                    out.i64(0);
                    out.count(4);
                    out.count(3);
                    out.raw(&[0xff; 3]);
                })
            },
        )
    }

    /// docs/spec/storage/end.md, Corrupt
    #[cfg(feature = "counters")]
    pub fn unhosted(&self, table: &str) -> Result<(), StorageError> {
        let txn = self.lock();
        txn.write_meta(
            &format!("{}{table}", super::views::id::HOSTED_TABLE_META),
            b"x",
        )
    }

    /// docs/spec/storage/end.md, Corrupt
    #[cfg(feature = "counters")]
    pub fn unforwarded(&self, mutation_id: &str) -> Result<(), StorageError> {
        let txn = self.lock();
        txn.atomic(|| {
            txn.driver.outbox_stage(crate::outbox::Frame::patched(
                mutation_id.to_owned(),
                txn.identity_key.read().as_ref().to_owned(),
                "notes:put",
                &value::Value::Null,
                &[],
                &[],
                &[],
                &[],
                &crate::outbox::Allocated::default(),
                &crate::outbox::Seals::default(),
                &crate::outbox::Outcome::Run(crate::outbox::Claim {
                    root: txn.replica_root()?,
                    writer: txn.replica_own()?.id,
                    key: txn.replica_own()?.key,
                    counter: 0,
                    clock: 1,
                    minted: 0,
                    time: 0,
                }),
            ))?;
            txn.origin_record_put(
                mutation_id.as_bytes(),
                &crate::types::Origin::PushForwarded(crate::types::Forwarded { barrier: 0 }),
            )
        })
    }

    /// docs/spec/storage/end.md, Corrupt
    #[cfg(feature = "counters")]
    pub fn misframed(&self, room: &str) -> Result<(), StorageError> {
        let txn = self.lock();
        let identity = txn.identity_key.read();
        let kept = super::room::Kept {
            author: 1,
            turn: 0,
            frame: Some(vec![0xff; 3]),
            verdicts: Vec::new(),
            answer: crate::room::Answer::Heard,
        };
        txn.driver
            .keys(&mut |keys| keys.room_frame_write(&identity, room, &kept))
    }

    /// docs/spec/storage/end.md, Sync; docs/spec/storage/durability.md, Marker
    pub fn unsynced(&self) {
        drop(self.driver.failed(lsm::Error::Indeterminate));
    }

    /// docs/spec/storage/end.md, Sync
    #[cfg(feature = "counters")]
    pub fn fail_sync(&self, fault: crate::outbox::Fault) {
        self.driver.outbox.lock().fail(fault);
    }

    /// docs/spec/storage/outbox.md, Damaged
    #[cfg(feature = "counters")]
    pub fn rot(&self) -> Result<(), StorageError> {
        self.driver.outbox.lock().rot()
    }

    /// docs/spec/storage/end.md, Sync
    #[cfg(feature = "counters")]
    pub fn fault(&self) -> crate::outbox::Fault {
        self.driver.outbox.lock().fault()
    }

    /// docs/spec/storage/end.md, Sync
    #[cfg(feature = "counters")]
    pub fn carry_fault(&self, ended: &Self) {
        if let met @ crate::outbox::Fault::Met { .. } = ended.fault() {
            self.fail_sync(met);
        }
    }

    /// docs/spec/storage/end.md, Sync
    pub fn unsure(&self) -> Option<crate::Unsure> {
        self.driver.outbox.lock().unsure()
    }

    /// docs/spec/storage/end.md, Sync
    pub fn reaches(&self, unsure: crate::Unsure) -> crate::Survived {
        self.driver.outbox.lock().reaches(unsure)
    }

    /// docs/spec/storage/lifecycle.yaml, Stepped; docs/spec/storage/end.md, Panic, Corrupt
    pub fn step(
        &self,
        work: &mut dyn FnMut(&super::Step<'_>) -> Result<(), StorageError>,
    ) -> Result<(), StorageError> {
        let scope = self.driver.enter()?;
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            work(&super::Step::new(self, scope))
        }))
        .map_err(|panic| self.panicked(&*panic));
        let exit = self.driver.leave(scope);
        exit.and(ran?).map_err(|error| self.driver.found(error))
    }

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

    /// docs/spec/sync/auth/partitions.yaml, Clear
    pub(super) fn partition_forget(&self) {
        self.fields.lock().forget();
        *self.held.lock() = super::held::Holds::default();
        self.rowed.write(None);
        self.lease.write(self.entropy.lock().uuid());
    }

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

    pub fn table(&self, table: &str) -> Result<Arc<crate::types::TableDef>, StorageError> {
        self.def(table)
    }

    pub fn walk(&self, table: &str) -> Result<Option<Arc<super::walk::Walk>>, StorageError> {
        self.runtime(table)
            .map(|runtime| runtime.walk.as_ref().map(Arc::clone))
    }

    /// docs/spec/fields/lineage.yaml, Filed
    pub fn named(&self, table: &str) -> Result<bool, StorageError> {
        self.tables.lock().named(table)
    }

    #[must_use]
    pub fn tables(&self) -> Vec<Arc<crate::types::TableDef>> {
        let mut defs: Vec<Arc<crate::types::TableDef>> = self.tables.lock().defs().collect();
        defs.sort_by(|a, b| a.name.cmp(&b.name));
        defs
    }

    /// docs/spec/runtime/handlers.yaml, Touched
    pub(super) fn runtime(&self, table: &str) -> Result<Arc<TableRuntime>, StorageError> {
        self.tables
            .lock()
            .runtime(table)?
            .ok_or_else(|| StorageError::InvalidIdent(table.to_owned()))
    }
}

impl Txn<'_> {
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
                StoreSchema::read(&manifest)
                    .map_err(|error| StorageError::corrupt("schema manifest", error.to_string()))
            })
            .transpose()
    }

    pub(super) fn replace_store(
        &self,
        schema: &StoreSchema,
        schema_signature: &str,
        schema_manifest: &[u8],
    ) -> Result<(), StorageError> {
        // docs/spec/storage/outbox.md, Restored
        self.driver
            .outbox_keep(&mut crate::outbox::Outbox::compact_held)?;
        let previous_generation = self.driver.generation();
        self.driver.begin_setup()?;
        let written = (|| -> Result<(), StorageError> {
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
            // docs/spec/storage/durability.md, Marker
            if let Some(Sent { sends, lift }) = self.store().emptied {
                let lift = lift.saturating_add(2);
                for (key, number) in [
                    (crate::keyspace::bootstrap::SENT_KEY, sends),
                    (crate::keyspace::bootstrap::LIFT_KEY, lift),
                    (
                        crate::keyspace::bootstrap::FLOOR_KEY,
                        sends.saturating_add(lift),
                    ),
                ] {
                    self.write_bootstrap(
                        key,
                        &crate::keyspace::bootstrap::number(i64::from(number)),
                    )?;
                }
            }
            self.restores_owe()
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
        let value = std::str::from_utf8(&bytes)
            .map_err(|error| StorageError::corrupt("leader fence", error.to_string()))?;
        let canonical = value == "0"
            || value
                .as_bytes()
                .first()
                .is_some_and(|first| first.is_ascii_digit() && *first != b'0')
                && value.as_bytes()[1..].iter().all(u8::is_ascii_digit);
        if !canonical {
            return Err(StorageError::corrupt(
                "leader fence",
                "not a canonical nonnegative integer".to_owned(),
            ));
        }
        value
            .parse::<i64>()
            .map_err(|error| StorageError::corrupt("leader fence", error.to_string()))
    }

    pub(super) fn bootstrap_read(&self, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        self.driver.keys(&mut |keys| keys.bootstrap_read(key))
    }

    pub(super) fn bootstrap_kept<T>(
        &self,
        key: &str,
        decode: impl Fn(&[u8]) -> Result<T, StorageError>,
    ) -> Result<Option<T>, StorageError> {
        self.driver
            .keys(&mut |keys| keys.bootstrap_kept(key, &decode))
    }

    pub(super) fn bootstrap_i64_read(&self, key: &str) -> Result<Option<i64>, StorageError> {
        self.driver.keys(&mut |keys| keys.bootstrap_number(key))
    }

    pub(super) fn bootstrap_contract_read(
        &self,
        key: &str,
    ) -> Result<Option<StoreContract>, StorageError> {
        self.bootstrap_read(key)?
            .map(|bytes| {
                StoreContract::decode(&bytes).map_err(|error| {
                    StorageError::corrupt("bootstrap contract", format!("{key}: {error}"))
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

    pub(super) fn atomic<T>(
        &self,
        write: impl FnOnce() -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        if self.scope() != Some(super::txn::Scope::Outside) {
            return write();
        }
        self.transact(write, |_| true)
    }

    /// docs/spec/sync/pages.yaml, Untaken
    pub(super) fn whole<T>(
        &self,
        write: impl FnOnce() -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        if self.scope() != Some(super::txn::Scope::Outside) {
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
        let replica_id = self.store().replica_id.read();
        self.enter(super::txn::Scope::Within);
        let written = write();
        self.enter(super::txn::Scope::Outside);
        let failed = match written {
            Ok(value) if lands(&value) => {
                match self.refs_drained().and_then(|()| self.transaction_commit()) {
                    Ok(()) => {
                        #[cfg(feature = "counters")]
                        crate::COMMITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        return Ok(value);
                    }
                    Err(error) => Err(error),
                }
            }
            written => written,
        };
        let rolled = self.rollback();
        self.rolled_back();
        self.store().replica_id.write(replica_id);
        match failed {
            Ok(value) => rolled.map(|()| value),
            Err(error) => Err(error.with_rollback(rolled)),
        }
    }

    pub(super) fn rollback(&self) -> Result<(), StorageError> {
        if self.driver.transaction_active() {
            self.driver.rollback()
        } else {
            Ok(())
        }
    }

    /// docs/spec/storage/durability.md, Cached
    pub(super) fn rolled_back(&self) {
        self.fields_forget();
        self.filed.take();
        self.store().rowed.write(None);
        self.store().held.lock().undo(None);
        self.store().rooms.lock().undo(0);
        self.store().fields.lock().roomed.undo(0);
    }

    pub(super) fn reset_candidate_projection(
        &self,
        schema: &StoreSchema,
        generation: i64,
    ) -> Result<(), StorageError> {
        self.driver.keys(&mut |keys| {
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
            crate::keyspace::bootstrap::MaterializeState::Unstarted.bytes(),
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

    #[cfg(feature = "counters")]
    pub(super) fn creation_time_floor_read(&self) -> Result<Option<f64>, StorageError> {
        self.creation_floor(&self.identity_key.read())
    }

    fn creation_floor(&self, identity: &str) -> Result<Option<f64>, StorageError> {
        Ok(self
            .driver
            .keys(&mut |keys| keys.mark_read(Mark::CreationTimeFloor, identity))?
            .map(f64::from_bits))
    }

    pub(super) fn creation_time_floor_raise(&self, value: f64) -> Result<(), StorageError> {
        self.raise_floor(&self.identity_key.read(), value)
    }

    fn raise_floor(&self, identity: &str, value: f64) -> Result<(), StorageError> {
        if !value.is_finite() || value <= 0.0 {
            return Ok(());
        }
        self.driver
            .keys(&mut |keys| keys.mark_write(Mark::CreationTimeFloor, identity, value.to_bits()))
    }

    pub(super) fn creation_time_note(&self, value: f64) {
        if !value.is_finite() {
            return;
        }
        self.driver.creation_time_note(value);
    }

    pub(super) fn seed(clock: &mut Clock, high: f64) {
        clock.observe(high);
        clock.mark(high);
    }

    pub(super) fn creation_time_high(&self) -> Result<f64, StorageError> {
        self.creation_high(&self.identity_key.read())
    }

    pub(super) fn creation_high(&self, identity: &str) -> Result<f64, StorageError> {
        if let Some(floor) = self.creation_floor(identity)? {
            return Ok(floor);
        }
        let scanned = self.max_creation_time(identity)?;
        self.raise_floor(identity, scanned)?;
        Ok(scanned)
    }

    #[cfg(feature = "counters")]
    pub(super) fn commit_seq_high_read(&self) -> Result<Option<i64>, StorageError> {
        self.commit_mark(&self.identity_key.read())
    }

    fn commit_mark(&self, identity: &str) -> Result<Option<i64>, StorageError> {
        self.driver
            .keys(&mut |keys| keys.mark_read(Mark::CommitSeq, identity))?
            .map(|high| {
                i64::try_from(high).map_err(|_| {
                    StorageError::corrupt("commit-sequence mark", format!("{high} is past an i64"))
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

    pub(super) fn commit_seq_high(&self) -> Result<i64, StorageError> {
        self.commit_high(&self.identity_key.read())
    }

    pub(super) fn commit_high(&self, identity: &str) -> Result<i64, StorageError> {
        let queued = self
            .driver
            .keys(&mut |keys| keys.remote_seq_high(identity))?;
        Ok(self
            .commit_mark(identity)?
            .map_or(queued, |high| high.max(queued)))
    }

    pub(super) fn transaction_begin(&self) -> Result<(), StorageError> {
        self.driver.begin()?;
        self.store().held.lock().begin();
        Ok(())
    }

    pub(super) fn transaction_commit(&self) -> Result<(), StorageError> {
        let (creation_time, commit_seq, queued) = self.driver.pending();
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
        self.store().rooms.lock().committed();
        self.store().fields.lock().roomed.committed();
        if let Some(reading) = unmarked {
            self.store().clock.lock().mark(reading);
        }
        Ok(())
    }

    fn max_creation_time(&self, identity: &str) -> Result<f64, StorageError> {
        let tables: Vec<Arc<TableDef>> = self.store().tables.lock().defs().collect();
        let mut max = 0.0_f64;
        for table in tables {
            let high = self
                .driver
                .keys(&mut |keys| keys.documents_watermark(&table.name, identity))?;
            if let Some(high) = high {
                max = max.max(high);
            }
        }
        Ok(max)
    }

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
