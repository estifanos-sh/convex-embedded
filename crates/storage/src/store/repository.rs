use super::{
    merge_hydrated_field_key, merge_hydration_effects, millis, wall_ms, FieldAt, MergeField,
    MergeOp, StorageError, Txn, MERGE_MATERIALIZED_CURSOR_KEY, READ_CAP,
    REPOSITORY_HYDRATE_MAX_BYTES,
};
use crate::keyspace::merge::Place;

/// Whether a checkpoint folded through `incoming` covers strictly more than one folded through
/// `existing`; a checkpoint without a cursor never advances.
fn fold_advances(existing: Option<&str>, incoming: Option<&str>) -> bool {
    match (existing, incoming) {
        (None, Some(_)) => true,
        (Some(existing), Some(incoming)) => incoming > existing,
        (_, None) => false,
    }
}

impl Txn<'_> {
    /// The checkpoint a manifest references, verified to be the one it describes.
    pub(super) fn merge_manifest_checkpoint(
        &self,
        manifest: &crate::types::MergeFieldManifest,
    ) -> Result<Option<crate::types::MergeCheckpoint>, StorageError> {
        let Some(reference) = &manifest.checkpoint else {
            return Ok(None);
        };
        let checkpoint = self
            .merge_checkpoint_read(&manifest.at(), manifest.epoch)?
            .ok_or_else(|| {
                StorageError::Unsatisfiable(
                    "merge manifest references a missing checkpoint".to_owned(),
                )
            })?;
        if checkpoint.kind != manifest.kind
            || checkpoint.hash != reference.hash
            || checkpoint.through_cursor != reference.through_cursor
        {
            return Err(StorageError::Unsatisfiable(
                "merge checkpoint no longer matches its manifest reference".to_owned(),
            ));
        }
        Ok(Some(checkpoint))
    }

    pub(super) fn merge_manifest_write(
        &self,
        manifest: &crate::types::MergeFieldManifest,
    ) -> Result<bool, StorageError> {
        crate::types::MergeFieldManifest::decode(manifest)?;
        let existing = self.merge_manifest_read(&manifest.at())?;
        if let Some(existing) = &existing {
            if existing == manifest {
                return Ok(false);
            }
            if manifest.version <= existing.version {
                return Err(StorageError::Unsatisfiable(
                    "merge manifest version must advance when its contents change".to_owned(),
                ));
            }
        }
        // The stored reference was checked against its checkpoint when it was written; reading
        // the checkpoint again for every tail group made each import cost the field's history.
        if !existing.is_some_and(|existing| {
            existing.checkpoint == manifest.checkpoint
                && existing.epoch == manifest.epoch
                && existing.kind == manifest.kind
        }) {
            self.merge_manifest_checkpoint(manifest)?;
        }
        let identity = self.identity_key.read();
        let updated = millis(wall_ms()?);
        self.driver.keys(&mut |keys| {
            keys.manifest_write(&identity, manifest, updated);
            Ok(())
        })?;
        Ok(true)
    }

    pub(super) fn merge_manifest_read(
        &self,
        at: &FieldAt<'_>,
    ) -> Result<Option<crate::types::MergeFieldManifest>, StorageError> {
        let identity = self.identity_key.read();
        let manifest = self
            .driver
            .keys(&mut |keys| keys.manifest_read(Place::new(&identity, at)))?;
        if let Some(manifest) = &manifest {
            crate::types::MergeFieldManifest::decode(manifest)?;
        }
        Ok(manifest)
    }

    /// Every manifest for one table's requested rows in one statement, keyed by row then field.
    /// Materializing a page consults this instead of reading a manifest per row and field. Manifests
    /// for fields outside `fields` are skipped before decoding, so a disclosed read never pays for
    /// the fields it will not materialise.
    pub(super) fn merge_manifests_page_read(
        &self,
        table: &str,
        row_ids: &[String],
        fields: &[crate::types::MergeFieldDef],
    ) -> Result<super::MergeManifestIndex, StorageError> {
        let selected: super::FxHashSet<&str> =
            fields.iter().map(|field| field.field.as_str()).collect();
        let mut manifests = super::MergeManifestIndex::default();
        let identity = self.identity_key.read();
        let mut sorted: Vec<&String> = row_ids.iter().collect();
        sorted.sort();
        sorted.dedup();
        self.driver.keys(&mut |keys| {
            for row_id in &sorted {
                for manifest in
                    keys.manifests_row(&identity, table, row_id, &|field| selected.contains(field))?
                {
                    crate::types::MergeFieldManifest::decode(&manifest)?;
                    manifests
                        .entry((*row_id).clone())
                        .or_default()
                        .insert(manifest.field.clone(), manifest);
                }
            }
            Ok(())
        })?;
        Ok(manifests)
    }

    pub(super) fn merge_manifest_delete(&self, at: &FieldAt<'_>) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            keys.manifest_delete(Place::new(&identity, at));
            Ok(())
        })
    }

    pub(super) fn merge_checkpoint_write(
        &self,
        checkpoint: &crate::types::MergeCheckpoint,
    ) -> Result<bool, StorageError> {
        crate::types::MergeCheckpoint::decode(checkpoint)?;
        if let Some(existing) = self.merge_checkpoint_read(&checkpoint.at(), checkpoint.epoch)? {
            if existing.matches(checkpoint) {
                return Ok(false);
            }
            if existing.kind != checkpoint.kind {
                return Err(StorageError::Unsatisfiable(
                    "merge checkpoint kind is immutable within one epoch".to_owned(),
                ));
            }
            if !fold_advances(
                existing.through_cursor.as_deref(),
                checkpoint.through_cursor.as_deref(),
            ) {
                return Err(StorageError::Unsatisfiable(
                    "merge checkpoint epoch is immutable unless its fold advances".to_owned(),
                ));
            }
        }
        if let Some(manifest) = self.merge_manifest_read(&checkpoint.at())? {
            if manifest.epoch == checkpoint.epoch {
                if manifest.kind != checkpoint.kind {
                    return Err(StorageError::Unsatisfiable(
                        "merge checkpoint kind does not match its manifest epoch".to_owned(),
                    ));
                }
                if let Some(reference) = manifest.checkpoint {
                    if (reference.hash != checkpoint.hash
                        || reference.through_cursor != checkpoint.through_cursor)
                        && !fold_advances(
                            reference.through_cursor.as_deref(),
                            checkpoint.through_cursor.as_deref(),
                        )
                    {
                        return Err(StorageError::Unsatisfiable(
                            "merge checkpoint would invalidate its manifest reference".to_owned(),
                        ));
                    }
                }
            }
        }
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            keys.checkpoint_write(&identity, checkpoint);
            Ok(())
        })?;
        Ok(true)
    }

    /// Keep beside the checkpoint stored at `at` and `epoch` what `field`, which stands on it, has
    /// learned since: a hydration installs the checkpoint and learns it again. Nothing when the
    /// field stands on no image or no checkpoint is stored.
    pub(super) fn merge_checkpoint_learn(
        &self,
        at: &FieldAt<'_>,
        epoch: i64,
        field: &crate::field::MergeField,
    ) -> Result<(), StorageError> {
        let Some(learned) = field.learned() else {
            return Ok(());
        };
        let Some(mut checkpoint) = self.merge_checkpoint_read(at, epoch)? else {
            return Ok(());
        };
        if checkpoint.learned == learned {
            return Ok(());
        }
        checkpoint.learned = learned;
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            keys.checkpoint_write(&identity, &checkpoint);
            Ok(())
        })
    }

    pub(super) fn merge_checkpoint_read(
        &self,
        at: &FieldAt<'_>,
        epoch: i64,
    ) -> Result<Option<crate::types::MergeCheckpoint>, StorageError> {
        if epoch < 0 {
            return Err(StorageError::Unsatisfiable(
                "merge checkpoint epoch cannot be negative".to_owned(),
            ));
        }
        let identity = self.identity_key.read();
        let checkpoint = self
            .driver
            .keys(&mut |keys| keys.checkpoint_read(Place::new(&identity, at), epoch))?;
        if let Some(checkpoint) = &checkpoint {
            crate::types::MergeCheckpoint::decode(checkpoint)?;
        }
        Ok(checkpoint)
    }

    pub(super) fn merge_materialized_cursor_key(&self) -> Result<[u8; 32], StorageError> {
        if let Some(bytes) = self.bootstrap_read(MERGE_MATERIALIZED_CURSOR_KEY)? {
            return bytes.try_into().map_err(|_| {
                StorageError::IncompatibleStore(
                    "materialized merge cursor key has invalid width".to_owned(),
                )
            });
        }
        let mut key = [0; 32];
        key[..16].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
        key[16..].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
        self.write_bootstrap(MERGE_MATERIALIZED_CURSOR_KEY, &key)?;
        Ok(key)
    }

    /// Reads of a field a schema change made collaborative, before its first edit seeds it: it
    /// holds its row's plain value and reads as that seed, the group the edit authors first, so
    /// what a read locates is what the edit anchors on. No manifest is written, or the edit would
    /// find the field already seeded.
    pub(super) fn merge_seed_read(
        &self,
        at: &FieldAt<'_>,
        kind: crate::types::MergeFieldKind,
        requests: Vec<crate::MergeMaterializedReadRequest>,
    ) -> Result<Vec<Result<crate::MergeMaterializedReadResult, StorageError>>, StorageError> {
        let seed = self
            .read_plain_field_value(at.table, at.row_id, at.field)?
            .ok_or(StorageError::Inadmissible(merge::Refusal::TargetNotLive))?;
        let scope = self.merge_lineage_ensure(at)?;
        let mut doc = MergeField::default().scoped(scope.lineage_key);
        crate::field::apply_repository_intent(
            &mut doc,
            kind,
            crate::field::SEED_ACTOR_ID,
            scope.epoch,
            None,
            &crate::types::MergeRepositoryIntentKind::Initializer {
                value: seed,
                plan: None,
            },
        )?;
        let reader = crate::field::MergeMaterializedReader::new(
            &doc,
            kind,
            scope,
            0,
            self.merge_materialized_cursor_key()?,
        );
        Ok(requests
            .into_iter()
            .map(|request| reader.execute(request))
            .collect())
    }

    pub(super) fn merge_forked_field(
        &self,
        table: &str,
        row_id: &str,
        field: &crate::types::MergeFieldDef,
        ops: &[MergeOp],
        replica_id: &str,
    ) -> Result<Option<MergeField>, StorageError> {
        let field_ops = ops.iter().filter(|op| {
            op.row.table == table && op.row.document_id == row_id && op.field == field.field
        });
        let manifest = self.merge_manifest_read(&FieldAt::new(table, row_id, &field.field))?;
        if manifest
            .as_ref()
            .is_some_and(|manifest| manifest.kind != field.kind)
        {
            return Err(StorageError::Unsatisfiable(
                "merge field kind does not match its manifest".to_owned(),
            ));
        }
        let doc = match manifest.as_ref() {
            Some(manifest) => self.merge_field_current_read(manifest, |doc| Ok(doc.fork()))?,
            None => MergeField::default().scoped(self.merge_lineage_key(&FieldAt::new(
                table,
                row_id,
                &field.field,
            ))?),
        };
        let mut doc = doc;
        let mut wrote = manifest.is_some();
        for op in field_ops {
            let intent = if !wrote && field.kind != crate::types::MergeFieldKind::Doc {
                let seed = match &op.seed {
                    Some(seed) => Some(seed.clone()),
                    None => self.read_plain_field_value(table, row_id, &field.field)?,
                };
                seed.map_or_else(
                    || crate::types::MergeRepositoryIntentKind::Operation(op.operation.clone()),
                    |seed| crate::types::MergeRepositoryIntentKind::SeededOperation {
                        operation: op.operation.clone(),
                        seed,
                    },
                )
            } else {
                crate::types::MergeRepositoryIntentKind::Operation(op.operation.clone())
            };
            // A plan bound to its writer's group reads as that group: a visibility edit names an
            // earlier group of the same writer, which no other actor may author.
            let (actor, counter) = match &op.operation {
                crate::types::MergeOperation::Plan {
                    group: Some(group), ..
                } if group.len() == 24 => (
                    merge::bytes::hex(&group[..16]),
                    group[16..].try_into().ok().map(u64::from_be_bytes),
                ),
                _ => (replica_id.to_owned(), None),
            };
            let _ = crate::field::apply_repository_intent(
                &mut doc,
                field.kind,
                &actor,
                u64::try_from(manifest.as_ref().map_or(0, |value| value.epoch)).map_err(|_| {
                    StorageError::Unsatisfiable("merge manifest epoch is negative".to_owned())
                })?,
                counter,
                &intent,
            )?;
            wrote = true;
        }
        Ok(wrote.then_some(doc))
    }

    pub(super) fn ensure_merge_manifest(
        &self,
        request: &crate::types::MergeRepositoryIntent,
    ) -> Result<crate::types::MergeFieldManifest, StorageError> {
        self.ensure_merge_manifest_for(&request.at(), request.kind)
    }

    pub(super) fn ensure_merge_manifest_for(
        &self,
        at: &FieldAt<'_>,
        kind: crate::types::MergeFieldKind,
    ) -> Result<crate::types::MergeFieldManifest, StorageError> {
        if let Some(manifest) = self.merge_manifest_read(at)? {
            if manifest.kind != kind {
                return Err(StorageError::Unsatisfiable(
                    "merge repository request kind does not match its manifest".to_owned(),
                ));
            }
            Ok(manifest)
        } else {
            // A pull discloses no lineage for a field without history whose canonical key is its
            // final key, so the first write records the key its groups name: a settlement that
            // rejects one reads it back.
            let epoch = if let Some(epoch) = self.merge_lineage_epoch(at)? {
                epoch
            } else {
                self.merge_lineage_ensure(at)?;
                0
            };
            let manifest = crate::types::MergeFieldManifest {
                table: at.table.to_owned(),
                row_id: at.row_id.to_owned(),
                field: at.field.to_owned(),
                kind,
                epoch,
                version: 1,
                frontier: Vec::new(),
                accepted_frontier: Vec::new(),
                accepted_cursor: None,
                checkpoint: None,
                held: true,
            };
            self.merge_manifest_write(&manifest)?;
            Ok(manifest)
        }
    }

    pub(super) fn merge_effects_for_manifest(
        &self,
        manifest: &crate::types::MergeFieldManifest,
    ) -> Result<Vec<crate::types::MergeEffectRecord>, StorageError> {
        let page = self.merge_effect_page_read(&manifest.at(), manifest.epoch, None, READ_CAP)?;
        if !page.is_done {
            return Err(StorageError::Unsatisfiable(
                "merge repository hydration exceeds its effect bound".to_owned(),
            ));
        }
        Ok(page.entries)
    }

    pub(super) fn merge_repository_hydrate(
        &self,
        manifest: &crate::types::MergeFieldManifest,
    ) -> Result<(MergeField, usize), StorageError> {
        self.merge_repository_hydrate_filtered(manifest, true, false)
    }

    /// The field as this store holds it at `manifest`'s version, pending effects included: the
    /// cached hydration when one exists, one hydration otherwise. Hydrating is linear in the
    /// field's history, so the paths that run on every page and every settlement read it here
    /// and hand their result back to the cache instead of hydrating again.
    ///
    /// The cached field carries its materialized engine: a fork clones the engine with the
    /// groups, so the paths that author or observe against the fork start from the current
    /// state instead of replaying the history, and the commit that admits the next group
    /// extends the engine rather than rebuilding it.
    /// Read the cached field in place, hydrating and caching it first when it is not held. A
    /// fork of a field copies its whole history, so a reader that only looks takes none.
    pub(super) fn merge_field_current_read<T>(
        &self,
        manifest: &crate::types::MergeFieldManifest,
        read: impl FnOnce(&MergeField) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let key = merge_hydrated_field_key(manifest);
        let mut cache = self.store().hydrated_field_cache.lock();
        if let Some((doc, _)) = cache.get_mut_with_bytes(&key) {
            doc.materialize(manifest.kind)?;
            return read(doc);
        }
        drop(cache);
        let (doc, bytes) = self.merge_repository_hydrate(manifest)?;
        doc.materialize(manifest.kind)?;
        let value = read(&doc)?;
        self.store()
            .hydrated_field_cache
            .lock()
            .insert(key, doc, bytes);
        Ok(value)
    }

    /// The field at `manifest`, taken out of the cache: the caller moves the manifest on and
    /// stages the field back under the new version, so the entry at this one is not copied and
    /// not kept. A caller that fails in between leaves the next reader to hydrate.
    pub(super) fn merge_field_current(
        &self,
        manifest: &crate::types::MergeFieldManifest,
    ) -> Result<(MergeField, usize), StorageError> {
        let key = merge_hydrated_field_key(manifest);
        let (doc, bytes) = self
            .store()
            .hydrated_field_cache
            .lock()
            .remove(&key)
            .map_or_else(|| self.merge_repository_hydrate(manifest), Ok)?;
        doc.materialize(manifest.kind)?;
        Ok((doc, bytes))
    }

    /// The groups this replica authored that the deployment has not accepted yet. Excluding them
    /// from the held groups' frontier gives the accepted frontier without a second hydration.
    pub(super) fn merge_pending_group_ids(
        &self,
        manifest: &crate::types::MergeFieldManifest,
    ) -> Result<merge::hash::HashSet<String>, StorageError> {
        let mut ids = merge::hash::HashSet::default();
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            keys.effects_pending(
                Place::new(&identity, &manifest.at()),
                manifest.epoch,
                &mut |payload| {
                    let group = merge::decode_group(payload).map_err(|error| {
                        StorageError::Unsatisfiable(format!(
                            "pending CRDT effect is not a canonical group: {error:?}"
                        ))
                    })?;
                    ids.insert(group.id);
                    Ok(true)
                },
            )
        })?;
        Ok(ids)
    }

    pub(super) fn merge_repository_hydrate_accepted(
        &self,
        manifest: &crate::types::MergeFieldManifest,
    ) -> Result<(MergeField, usize), StorageError> {
        self.merge_repository_hydrate_filtered(manifest, false, false)
    }

    pub(super) fn merge_repository_hydrate_filtered(
        &self,
        manifest: &crate::types::MergeFieldManifest,
        include_pending: bool,
        include_rejected: bool,
    ) -> Result<(MergeField, usize), StorageError> {
        #[cfg(feature = "testkit")]
        super::projection::HYDRATIONS.with(|count| count.set(count.get() + 1));
        let checkpoint = self.merge_manifest_checkpoint(manifest)?;
        let mut effects = self.merge_effects_for_manifest(manifest)?;
        if !include_pending {
            effects.retain(|effect| {
                matches!(
                    effect.status,
                    crate::types::MergeEffectStatus::Applied
                        | crate::types::MergeEffectStatus::Accepted
                )
            });
        } else if include_rejected {
            for effect in &mut effects {
                if effect.status == crate::types::MergeEffectStatus::Rejected {
                    effect.status = crate::types::MergeEffectStatus::Pending;
                }
            }
        }
        let bytes = checkpoint.as_ref().map_or(0, |value| value.bytes.len())
            + effects
                .iter()
                .map(|effect| effect.payload.len())
                .sum::<usize>();
        let effects = merge_hydration_effects(checkpoint.as_ref(), effects)?;
        let doc = crate::field::hydrate_field(
            manifest,
            self.merge_lineage_key(&manifest.at())?,
            checkpoint.as_ref(),
            &effects,
            READ_CAP,
            REPOSITORY_HYDRATE_MAX_BYTES,
        )?;
        Ok((doc, bytes))
    }

    pub(super) fn merge_repository_has_pending(
        &self,
        manifest: &crate::types::MergeFieldManifest,
    ) -> Result<bool, StorageError> {
        let identity = self.identity_key.read();
        let mut pending = false;
        self.driver.keys(&mut |keys| {
            keys.effects_pending(
                Place::new(&identity, &manifest.at()),
                manifest.epoch,
                &mut |_| {
                    pending = true;
                    Ok(false)
                },
            )
        })?;
        Ok(pending)
    }

    pub(super) fn merge_repository_value_for_manifest(
        &self,
        manifest: &crate::types::MergeFieldManifest,
        kind: crate::types::MergeFieldKind,
        shape: Option<&serde_json::Value>,
    ) -> Result<Option<serde_json::Value>, StorageError> {
        if manifest.kind != kind {
            return Err(StorageError::Unsatisfiable(
                "merge field kind does not match its manifest".to_owned(),
            ));
        }
        self.merge_field_current_read(manifest, |doc| {
            crate::field::merge_doc_value(doc, kind, shape)
        })
        .map(Some)
    }
}
