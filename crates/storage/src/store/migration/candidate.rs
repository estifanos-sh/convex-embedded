use crate::keyspace::bootstrap::{
    self, ACTIVE_CONTRACT_KEY, ACTIVE_GENERATION_KEY, CANDIDATE_CHECK_CURSOR_KEY,
    CANDIDATE_CONTRACT_KEY, CANDIDATE_COPY_CURSOR_KEY, CANDIDATE_COPY_STATE_KEY,
    CANDIDATE_DELETE_STATE_KEY, CANDIDATE_FINALIZE_STATE_KEY, CANDIDATE_GENERATION_KEY,
    CANDIDATE_MATERIALIZE_CURSOR_KEY, CANDIDATE_MATERIALIZE_STATE_KEY,
    CANDIDATE_QUEUE_POLICY_CURSOR_KEY, CANDIDATE_QUEUE_POLICY_STATE_KEY, CANDIDATE_SOURCE_KEY,
    CopyState, DELETED_GENERATIONS_KEY, DeleteState, FinalizeState, Layout, MaterializeState,
    NEXT_GENERATION_KEY, PolicyState,
};
use crate::keyspace::record::Values;
use crate::store::documents::Tables;
use crate::store::writes::carried::unsealed;
use crate::store::{
    MigrationCandidate, SCHEMA_MANIFEST_KEY, SCHEMA_SIGNATURE_KEY, StorageError, StoreContract,
    StoreSchema, Txn, contract_matches_current_layout,
};
use crate::types::TablePlacement;

const CANDIDATE_KEYS: [&str; 11] = [
    CANDIDATE_GENERATION_KEY,
    CANDIDATE_SOURCE_KEY,
    CANDIDATE_CONTRACT_KEY,
    CANDIDATE_COPY_STATE_KEY,
    CANDIDATE_MATERIALIZE_STATE_KEY,
    CANDIDATE_FINALIZE_STATE_KEY,
    CANDIDATE_COPY_CURSOR_KEY,
    CANDIDATE_MATERIALIZE_CURSOR_KEY,
    CANDIDATE_QUEUE_POLICY_STATE_KEY,
    CANDIDATE_QUEUE_POLICY_CURSOR_KEY,
    CANDIDATE_DELETE_STATE_KEY,
];

/// docs/spec/storage/migration.md, Candidate, Abandoned
pub(super) struct Claim {
    pub(super) generation: i64,
    source: Option<i64>,
    pub(super) abandoned: bool,
}

impl Txn<'_> {
    pub(super) fn claim(&self) -> Result<Option<Claim>, StorageError> {
        let Some(generation) = self.bootstrap_i64_read(CANDIDATE_GENERATION_KEY)? else {
            return Ok(None);
        };
        Ok(Some(Claim {
            generation,
            source: self.bootstrap_i64_read(CANDIDATE_SOURCE_KEY)?,
            abandoned: self.candidate_abandoned()?,
        }))
    }

    fn candidate_abandoned(&self) -> Result<bool, StorageError> {
        Ok(self
            .bootstrap_read(CANDIDATE_DELETE_STATE_KEY)?
            .as_deref()
            .and_then(DeleteState::decode)
            == Some(DeleteState::Authorized))
    }

    /// docs/spec/storage/migration.md, Candidate
    pub(super) fn candidate_owned(&self, generation: i64) -> Result<i64, StorageError> {
        let active = self.active_generation()?;
        if self.candidate_abandoned()? {
            return Err(StorageError::Unsatisfiable(
                "candidate generation is authorized only for deletion".to_owned(),
            ));
        }
        self.claim()?
            .filter(|claim| claim.generation == generation && claim.source == Some(active))
            .map(|_| active)
            .ok_or_else(|| {
                StorageError::Unsatisfiable(
                    "candidate generation is not owned by the active generation".to_owned(),
                )
            })
    }

    /// docs/spec/storage/durability.md, Marker; docs/spec/storage/migration.md, Abandoned
    pub(crate) fn candidate_stands(&self) -> Result<bool, StorageError> {
        Ok(self.claim()?.is_some_and(|claim| !claim.abandoned))
    }

    /// docs/spec/storage/migration.md, Abandoned
    pub(crate) fn candidate_stale(
        &self,
        active_generation: i64,
    ) -> Result<Option<i64>, StorageError> {
        let Some(claim) = self.claim()? else {
            return Ok(None);
        };
        ahead(claim.generation, active_generation)?;
        if !claim.abandoned {
            self.atomic(|| {
                self.write_bootstrap(CANDIDATE_DELETE_STATE_KEY, DeleteState::Authorized.bytes())
            })?;
        }
        Ok(Some(claim.generation))
    }

    /// docs/spec/storage/migration.md, Candidate
    pub(super) fn migration_prepare(
        &self,
        schema: &StoreSchema,
    ) -> Result<MigrationCandidate, StorageError> {
        StoreSchema::decode(schema)?;
        let wanted = StoreContract::for_schema(schema);
        let target = wanted.encode();
        let layout = self.store().layout()?;
        if layout == Layout::Empty {
            self.replace_store(schema, &schema.hash, &schema.encode())?;
            self.activate_schema(schema)?;
            self.replica_id()?;
            return Ok(standing(self.driver.generation(), Vec::new()));
        }
        if layout != Layout::Bootstrapped {
            return Err(StorageError::IncompatibleStore(
                "the store has no current bootstrap layout; the store was preserved".to_owned(),
            ));
        }
        let active = self.active_generation()?;
        self.driver.generation_write(active);
        let current = self.bootstrap_read(ACTIVE_CONTRACT_KEY)?.as_deref() == Some(&target[..]);
        let replaced = (!current).then(|| self.schema_replaced()).transpose()?;
        self.leader_fence_read()?;
        let deleted = self.deleted_generations_read()?;
        let Some((stored, contract)) = replaced else {
            return self.migration_stands(schema, active, deleted);
        };
        if contract.bootstrap_layout_hash != wanted.bootstrap_layout_hash {
            return Err(StorageError::IncompatibleStore(
                "the bootstrap layout fingerprint changed without a supported store-contract upgrade; the store was preserved"
                    .to_owned(),
            ));
        }
        if contract.generation_layout_hash != wanted.generation_layout_hash
            || contract.origin_writer_hash != wanted.origin_writer_hash
        {
            return Err(StorageError::IncompatibleStore(
                "the generation layout or origin writer differs from the current physical layout; the store was preserved"
                    .to_owned(),
            ));
        }
        // docs/spec/storage/migration.md, Widened
        let refused = self.driver.keys(&mut |keys| keys.restore_refuses())?;
        if schema.widens(&stored, refused)? {
            self.schema_widen(schema, &target)?;
            return self.migration_stands(schema, active, deleted);
        }
        let (candidate, cleanup) = match self.candidate_resume(active, &target)? {
            Some(resumed) => (resumed, None),
            None => match self.candidate_stale(active)? {
                Some(stale) => (stale, Some(stale)),
                None => (self.candidate_create(schema, active, &target)?, None),
            },
        };
        Ok(MigrationCandidate {
            candidate_generation: candidate,
            cleanup_generation: cleanup,
            required: cleanup.is_none(),
            ..standing(active, deleted)
        })
    }

    /// docs/spec/storage/migration.md, Abandoned
    fn migration_stands(
        &self,
        schema: &StoreSchema,
        active: i64,
        mut deleted: Vec<i64>,
    ) -> Result<MigrationCandidate, StorageError> {
        self.activate_schema(schema)?;
        self.replica_id()?;
        deleted.extend(self.candidate_stale(active)?);
        Ok(standing(active, deleted))
    }

    fn schema_replaced(&self) -> Result<(StoreSchema, StoreContract), StorageError> {
        let schema = self.stored_schema_manifest()?.ok_or_else(unmanifested)?;
        let contract = self
            .bootstrap_contract_read(ACTIVE_CONTRACT_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "bootstrap has no active contract; the store was preserved".to_owned(),
                )
            })?;
        if !contract_matches_current_layout(&contract) || contract.app_schema_hash != schema.hash {
            return Err(StorageError::IncompatibleStore(
                "the active contract does not match the current exact physical layout and schema; the store was preserved"
                    .to_owned(),
            ));
        }
        Ok((schema, contract))
    }

    /// docs/spec/storage/migration.md, Widened
    fn schema_widen(&self, schema: &StoreSchema, contract: &[u8]) -> Result<(), StorageError> {
        self.driver.synchronous(true);
        let written = self.atomic(|| {
            self.write_meta(SCHEMA_SIGNATURE_KEY, schema.hash.as_bytes())?;
            self.write_meta(SCHEMA_MANIFEST_KEY, &schema.encode())?;
            self.write_bootstrap(ACTIVE_CONTRACT_KEY, contract)
        });
        self.driver.synchronous(false);
        written
    }

    /// docs/spec/storage/migration.md, Units
    fn candidate_resume(&self, active: i64, contract: &[u8]) -> Result<Option<i64>, StorageError> {
        let claim = self
            .claim()?
            .filter(|claim| claim.source == Some(active) && !claim.abandoned);
        let Some(claim) = claim else {
            return Ok(None);
        };
        let kept = self.bootstrap_read(CANDIDATE_CONTRACT_KEY)?;
        Ok((kept.as_deref() == Some(contract)).then_some(claim.generation))
    }

    fn candidate_create(
        &self,
        schema: &StoreSchema,
        active: i64,
        contract: &[u8],
    ) -> Result<i64, StorageError> {
        let generation = self
            .bootstrap_i64_read(NEXT_GENERATION_KEY)?
            .unwrap_or_else(|| active.saturating_add(1));
        ahead(generation, active)?;
        self.atomic(|| {
            self.under(generation, &mut || {
                self.write_meta(SCHEMA_SIGNATURE_KEY, schema.hash.as_bytes())?;
                self.write_meta(SCHEMA_MANIFEST_KEY, &schema.encode())?;
                for (key, value) in [
                    (CANDIDATE_GENERATION_KEY, &*bootstrap::number(generation)),
                    (CANDIDATE_SOURCE_KEY, &*bootstrap::number(active)),
                    (CANDIDATE_CONTRACT_KEY, contract),
                    (CANDIDATE_COPY_STATE_KEY, CopyState::Unstarted.bytes()),
                    (
                        CANDIDATE_MATERIALIZE_STATE_KEY,
                        MaterializeState::Unstarted.bytes(),
                    ),
                    (
                        CANDIDATE_FINALIZE_STATE_KEY,
                        FinalizeState::Unstarted.bytes(),
                    ),
                    (
                        CANDIDATE_QUEUE_POLICY_STATE_KEY,
                        PolicyState::Collection.bytes(),
                    ),
                    (
                        NEXT_GENERATION_KEY,
                        &*bootstrap::number(generation.saturating_add(1)),
                    ),
                ] {
                    self.write_bootstrap(key, value)?;
                }
                for key in [
                    CANDIDATE_DELETE_STATE_KEY,
                    CANDIDATE_COPY_CURSOR_KEY,
                    CANDIDATE_MATERIALIZE_CURSOR_KEY,
                    CANDIDATE_QUEUE_POLICY_CURSOR_KEY,
                ] {
                    self.bootstrap_delete(key)?;
                }
                Ok(())
            })
        })?;
        Ok(generation)
    }

    pub(super) fn candidate_target(
        &self,
        schema: &StoreSchema,
    ) -> Result<StoreContract, StorageError> {
        let kept = self
            .bootstrap_contract_read(CANDIDATE_CONTRACT_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "candidate target contract is missing; the active store was preserved"
                        .to_owned(),
                )
            })?;
        let target = StoreContract::for_schema(schema);
        self.active_contract()?;
        self.leader_fence_read()?;
        if kept != target {
            return Err(StorageError::IncompatibleStore(
                "candidate contract no longer matches the target".to_owned(),
            ));
        }
        Ok(target)
    }

    pub(super) fn candidate_publish(
        &self,
        schema: &StoreSchema,
        generation: i64,
        active: i64,
        target: &StoreContract,
    ) -> Result<(), StorageError> {
        // docs/spec/storage/outbox.md, Restored
        self.driver.fence(false)?;
        self.driver
            .outbox_keep(&mut crate::outbox::Outbox::compact_held)?;
        // docs/spec/storage/outbox.md, Restored
        let refused = self.driver.keys(&mut |keys| keys.restore_refuses())?;
        let due = {
            let previous = self.store().tables.lock();
            schema.tables.iter().any(|table| {
                table.placement == TablePlacement::Device
                    && previous.def(&table.name).is_none_or(|before| {
                        before.placement != TablePlacement::Device
                            || refused && before.document != table.document
                    })
            })
        };
        self.store().tables.write(Tables::new(schema));
        let (max_commit_seq, creation_high) = self.under(generation, &mut || {
            Ok((self.commit_seq_high()?, self.creation_time_high()?))
        })?;

        self.driver.synchronous(true);
        let contract = target.encode();
        let cutover = self.atomic(|| {
            if self.bootstrap_i64_read(ACTIVE_GENERATION_KEY)? != Some(active) {
                return Err(StorageError::IncompatibleStore(
                    "active generation changed during migration".to_owned(),
                ));
            }
            self.write_bootstrap(ACTIVE_GENERATION_KEY, &bootstrap::number(generation))?;
            self.write_bootstrap(ACTIVE_CONTRACT_KEY, &contract)?;
            let mut deleted = self.deleted_generations_read()?;
            if !deleted.contains(&active) {
                deleted.push(active);
            }
            self.deleted_generations_write(&deleted)?;
            self.bootstrap_delete(CANDIDATE_CHECK_CURSOR_KEY)?;
            self.candidate_forget()?;
            // docs/spec/storage/migration.md, Policy
            self.cut_marks(generation)?;
            if due {
                self.under(generation, &mut || self.restores_owe())?;
            }
            Ok(())
        });
        self.driver.synchronous(false);
        cutover?;
        self.driver.generation_write(generation);
        self.store().reset_commit_seq_cache(max_commit_seq);
        self.store().clock.lock().observe(creation_high);
        *self.store().replica_id.lock() = None;
        self.store().held.lock().forget();
        Ok(())
    }

    /// docs/spec/storage/migration.md, Policy
    fn cut_marks(&self, generation: i64) -> Result<(), StorageError> {
        let mut after = None;
        while let Some((at, pending)) = self.under(generation, &mut || self.writes().walk(after))? {
            after = Some(at);
            if let crate::types::Unreleased::Cut { envelope } = pending {
                let id = unsealed(&envelope)?.push.mutation_id;
                self.driver.outbox_stage(crate::outbox::Frame::Cut(id))?;
            }
        }
        Ok(())
    }

    pub(super) fn candidate_forget(&self) -> Result<(), StorageError> {
        for key in CANDIDATE_KEYS {
            self.bootstrap_delete(key)?;
        }
        Ok(())
    }

    pub(super) fn deleted_generations_read(&self) -> Result<Vec<i64>, StorageError> {
        let Some(bytes) = self.bootstrap_read(DELETED_GENERATIONS_KEY)? else {
            return Ok(Vec::new());
        };
        let corrupt = |error: StorageError| {
            StorageError::IncompatibleStore(format!(
                "deleted generation metadata is corrupt: {error}"
            ))
        };
        let mut values = Values::new(&bytes);
        let count = usize::try_from(values.int().map_err(corrupt)?).unwrap_or(usize::MAX);
        let mut generations = Vec::with_capacity(count.min(bytes.len()));
        for _ in 0..count {
            generations.push(values.int().map_err(corrupt)?);
        }
        if generations.iter().any(|generation| *generation < 0) {
            return Err(StorageError::IncompatibleStore(
                "deleted generation metadata contains a negative generation".to_owned(),
            ));
        }
        Ok(generations)
    }

    pub(super) fn deleted_generations_write(
        &self,
        generations: &[i64],
    ) -> Result<(), StorageError> {
        self.write_bootstrap(
            DELETED_GENERATIONS_KEY,
            &bootstrap::generations(generations),
        )
    }
}

const fn standing(active: i64, deleted: Vec<i64>) -> MigrationCandidate {
    MigrationCandidate {
        active_generation: active,
        candidate_generation: active,
        cleanup_generation: None,
        deleted_generations: deleted,
        required: false,
    }
}

fn ahead(generation: i64, active: i64) -> Result<(), StorageError> {
    if generation > active {
        return Ok(());
    }
    Err(StorageError::IncompatibleStore(
        "candidate generation metadata is not ahead of the active generation; the store was preserved"
            .to_owned(),
    ))
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub(super) fn unmanifested() -> StorageError {
    StorageError::IncompatibleStore(
        "active generation has no stored schema manifest; the store was preserved".to_owned(),
    )
}
