use super::{
    merge_hydrated_field_key, millis, wall_ms, FieldAt, MergeField, MergeOp, StorageError, Txn,
    MERGE_MATERIALIZED_CURSOR_KEY,
};
use crate::keyspace::merge::{CheckpointHead, Place};

/// Whether a checkpoint folded through `incoming` covers strictly more than one folded through
/// `existing`; a checkpoint without a cursor never advances.
fn fold_advances(existing: Option<i64>, incoming: Option<i64>) -> bool {
    match (existing, incoming) {
        (None, Some(_)) => true,
        (Some(existing), Some(incoming)) => incoming > existing,
        (_, None) => false,
    }
}

impl Txn<'_> {
    /// The head of the checkpoint a manifest references, verified to be the one it describes.
    pub(super) fn merge_manifest_checkpoint(
        &self,
        manifest: &crate::types::MergeFieldManifest,
    ) -> Result<Option<CheckpointHead>, StorageError> {
        let Some(reference) = &manifest.checkpoint else {
            return Ok(None);
        };
        let checkpoint = self.merge_checkpoint_head(&manifest.at())?.ok_or_else(|| {
            StorageError::Unsatisfiable("merge manifest references a missing checkpoint".to_owned())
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
            existing.checkpoint == manifest.checkpoint && existing.kind == manifest.kind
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

    /// Writes the checkpoint `head` describes at `at`, its bytes the chunks of the image it names,
    /// which already lie in the store. A checkpoint is told apart from the one stored by its kind,
    /// cursor and hash, read from the stored head alone, never by its bytes; answers whether it
    /// was written.
    pub(super) fn merge_checkpoint_write(
        &self,
        at: &FieldAt<'_>,
        head: &CheckpointHead,
    ) -> Result<bool, StorageError> {
        head.check(at)?;
        let identity = self.identity_key.read();
        let existing = self
            .driver
            .keys(&mut |keys| keys.checkpoint_head_read(Place::new(&identity, at)))?;
        let checkpoint = head;
        if let Some(existing) = existing {
            if existing.kind == checkpoint.kind
                && existing.through_cursor == checkpoint.through_cursor
                && existing.hash == checkpoint.hash
            {
                return Ok(false);
            } else if existing.kind != checkpoint.kind {
                return Err(StorageError::Unsatisfiable(
                    "merge checkpoint kind is immutable".to_owned(),
                ));
            } else if !fold_advances(existing.through_cursor, checkpoint.through_cursor) {
                return Err(StorageError::Unsatisfiable(
                    "merge checkpoint is immutable unless its fold advances".to_owned(),
                ));
            }
        }
        if let Some(manifest) = self.merge_manifest_read(at)? {
            if manifest.kind != checkpoint.kind {
                return Err(StorageError::Unsatisfiable(
                    "merge checkpoint kind does not match its manifest".to_owned(),
                ));
            }
            if let Some(reference) = manifest.checkpoint {
                if (reference.hash != checkpoint.hash
                    || reference.through_cursor != checkpoint.through_cursor)
                    && !fold_advances(reference.through_cursor, checkpoint.through_cursor)
                {
                    return Err(StorageError::Unsatisfiable(
                        "merge checkpoint would invalidate its manifest reference".to_owned(),
                    ));
                }
            }
        }
        let owner = self.store().open_id;
        self.driver.keys(&mut |keys| {
            keys.checkpoint_head_write(Place::new(&identity, at), &owner, checkpoint)
        })?;
        Ok(true)
    }

    /// Keep beside the checkpoint stored at `at` what `field`, which stands on it, has learned
    /// since: a hydration installs the checkpoint and learns it again. A field standing on no image
    /// or having learned nothing keeps nothing.
    pub(super) fn merge_checkpoint_learn(
        &self,
        at: &FieldAt<'_>,
        field: &crate::field::MergeField,
    ) -> Result<(), StorageError> {
        self.merge_learned_write(at, field.learned().as_deref())
    }

    pub(super) fn merge_learned_write(
        &self,
        at: &FieldAt<'_>,
        learned: Option<&[u8]>,
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            keys.learned_write(Place::new(&identity, at), learned);
            Ok(())
        })
    }

    pub(super) fn merge_learned_read(
        &self,
        at: &FieldAt<'_>,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.learned_read(Place::new(&identity, at)))
    }

    pub(super) fn merge_checkpoint_head(
        &self,
        at: &FieldAt<'_>,
    ) -> Result<Option<CheckpointHead>, StorageError> {
        let identity = self.identity_key.read();
        let head = self
            .driver
            .keys(&mut |keys| keys.checkpoint_head_read(Place::new(&identity, at)))?;
        if let Some(head) = &head {
            head.check(at)?;
        }
        Ok(head)
    }

    /// The image `image` names, read a chunk at a time into the image it decodes to, every chunk
    /// handed to `seen` as it is read, whether or not the bytes so far decode: no read holds the
    /// image's bytes whole, and a caller that checks them sees all of them first.
    pub(super) fn merge_image_read(
        &self,
        image: &[u8; 16],
        seen: &mut dyn FnMut(&[u8]),
    ) -> Result<Result<merge::image::Image, merge::WireError>, StorageError> {
        let identity = self.identity_key.read();
        let mut reader = Ok(merge::image::ImageReader::default());
        self.driver.keys(&mut |keys| {
            keys.image_chunks(&identity, image, &mut |chunk| {
                seen(chunk);
                if let Ok(held) = &mut reader {
                    if let Err(error) = held.feed(chunk) {
                        reader = Err(error);
                    }
                }
                Ok(())
            })
        })?;
        Ok(reader.and_then(merge::image::ImageReader::finish))
    }

    /// Drops an image no checkpoint names: one staged for a write that is not installing it.
    pub(super) fn image_discard(&self, image: &[u8; 16]) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        let owner = self.store().open_id;
        self.driver.keys(&mut |keys| {
            keys.image_clear(&identity, image);
            keys.staging_unmark(&identity, &owner, image);
            Ok(())
        })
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
        requests: Vec<crate::MergeRead>,
    ) -> Result<Vec<Result<crate::MergeReadAnswer, StorageError>>, StorageError> {
        let seed = self
            .read_plain_field_value(at.table, at.row_id, at.field)?
            .ok_or(StorageError::Inadmissible(merge::Refusal::TargetNotLive))?;
        let scope = self.merge_lineage_ensure(at)?;
        let mut doc = MergeField::default().scoped(scope.lineage_key);
        crate::field::apply_repository_intent(
            &mut doc,
            kind,
            crate::field::SEED_ACTOR,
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
        replica_id: [u8; 16],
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
                    group[..16].try_into().unwrap_or(replica_id),
                    group[16..].try_into().ok().map(u64::from_be_bytes),
                ),
                crate::types::MergeOperation::Plan { .. } => (replica_id, None),
            };
            let _ = crate::field::apply_repository_intent(
                &mut doc, field.kind, actor, counter, &intent,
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
            self.merge_lineage_ensure(at)?;
            let manifest = crate::types::MergeFieldManifest {
                table: at.table.to_owned(),
                row_id: at.row_id.to_owned(),
                field: at.field.to_owned(),
                kind,
                version: 1,
                accepted_cursor: None,
                checkpoint: None,
                held: true,
            };
            self.merge_manifest_write(&manifest)?;
            self.merge_rendered_write(&manifest, &MergeField::default())?;
            Ok(manifest)
        }
    }

    /// Every effect the field holds, read a page at a time: each read is bounded, and the field's
    /// history is read once whatever its length.
    pub(super) fn merge_repository_hydrate(
        &self,
        manifest: &crate::types::MergeFieldManifest,
    ) -> Result<MergeField, StorageError> {
        let checkpoint = self.merge_manifest_checkpoint(manifest)?;
        let learned = match checkpoint {
            Some(_) => self.merge_learned_read(&manifest.at())?,
            None => None,
        };
        // The image is read a chunk at a time into what the field keeps of it.
        let image = checkpoint
            .as_ref()
            .filter(|head| head.size > 0)
            .map(|head| {
                let image = self
                    .merge_image_read(&head.image, &mut |_| {})?
                    .map_err(|error| StorageError::Inadmissible(error.refusal()))?;
                Ok::<_, StorageError>(image)
            })
            .transpose()?;
        let mut doc = crate::field::hydrate_field(
            manifest,
            self.merge_lineage_key(&manifest.at())?,
            image,
            learned.as_deref(),
        )?;
        let after = checkpoint.as_ref().and_then(|value| value.through_cursor);
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            keys.effects_replay(
                Place::new(&identity, &manifest.at()),
                after,
                &mut |payload| doc.admit_hydrated(manifest.kind, payload),
            )
        })?;
        drop(identity);
        self.merge_projection_adopt(manifest, &doc)?;
        Ok(doc)
    }

    /// The field as this store holds it at `manifest`'s version, pending effects included: the
    /// cached hydration when one exists, one hydration otherwise. Hydrating is linear in the
    /// field's history, so the paths that author into or read through the engine read it here
    /// and hand their result back to the cache instead of hydrating again; a row read reads the
    /// field's rendered copy instead.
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
        let mut cache = self.store().resident_fields.lock();
        if let Some(doc) = cache.get_mut(&key) {
            doc.materialize(manifest.kind)?;
            return read(doc);
        }
        drop(cache);
        let doc = self.merge_repository_hydrate(manifest)?;
        doc.materialize(manifest.kind)?;
        let value = read(&doc)?;
        self.store().resident_fields.lock().insert(&key, doc);
        Ok(value)
    }

    /// The field at `manifest`, taken out of the cache: the caller moves the manifest on and
    /// stages the field back under the new version, so the entry at this one is not copied and
    /// not kept. A caller that fails in between leaves the next reader to hydrate.
    pub(super) fn merge_field_current(
        &self,
        manifest: &crate::types::MergeFieldManifest,
    ) -> Result<MergeField, StorageError> {
        let key = merge_hydrated_field_key(manifest);
        let doc = self
            .store()
            .resident_fields
            .lock()
            .remove(&key)
            .map_or_else(|| self.merge_repository_hydrate(manifest), Ok)?;
        doc.materialize(manifest.kind)?;
        Ok(doc)
    }

    pub(super) fn merge_repository_has_pending(
        &self,
        manifest: &crate::types::MergeFieldManifest,
    ) -> Result<bool, StorageError> {
        self.merge_field_has_pending(&manifest.at())
    }

    fn merge_field_has_pending(&self, at: &FieldAt<'_>) -> Result<bool, StorageError> {
        let identity = self.identity_key.read();
        let mut pending = false;
        self.driver.keys(&mut |keys| {
            keys.effects_pending(Place::new(&identity, at), &mut |_, _| {
                pending = true;
                Ok(false)
            })
        })?;
        Ok(pending)
    }

    /// A store job's end: every resident field this session has not written goes, unless it has
    /// a pending write. A field whose pending state cannot be read goes too: it is hydrated again
    /// when next needed.
    pub(super) fn resident_settle(&self) {
        let unwritten = self.store().resident_fields.lock().unwritten();
        let idle: Vec<_> = unwritten
            .into_iter()
            .filter(|(table, row_id, field)| {
                !matches!(
                    self.merge_field_has_pending(&FieldAt::new(table, row_id, field)),
                    Ok(true)
                )
            })
            .collect();
        self.store().resident_fields.lock().settle(&idle);
    }

    /// Writes the value `doc` renders at `manifest`'s version as the field's rendered copy, in the
    /// transaction that moves the field there, so a row read never hydrates the field. Every
    /// change to what a field renders moves its version, so a copy at the version stands. A root
    /// text's copy is its paged projection, which an edit rewrites only where it changed; a
    /// search index over it reads what changed.
    pub(super) fn merge_rendered_write(
        &self,
        manifest: &crate::types::MergeFieldManifest,
        doc: &MergeField,
    ) -> Result<(), StorageError> {
        if manifest.kind == crate::types::MergeFieldKind::Text {
            let searched = self.searched(manifest)?;
            let changed = self.merge_projection_write(manifest, doc, searched)?;
            if searched {
                self.search_text(manifest, doc, changed.as_deref())?;
            }
            return Ok(());
        }
        let identity = self.identity_key.read();
        let stood = self
            .driver
            .keys(&mut |keys| keys.rendered_version(Place::new(&identity, &manifest.at())))?;
        drop(identity);
        if stood == Some(manifest.version) {
            return Ok(());
        }
        let table = self.store().def(&manifest.table)?;
        let Some(field) = table
            .merge_fields
            .iter()
            .find(|field| field.field == manifest.field)
        else {
            return Ok(());
        };
        let value = crate::field::merge_doc_value(doc, manifest.kind, field.shape.as_ref())?;
        self.merge_rendered_value_write(manifest, &value)
    }

    pub(super) fn merge_rendered_value_write(
        &self,
        manifest: &crate::types::MergeFieldManifest,
        value: &value::Value,
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            keys.rendered_write(
                Place::new(&identity, &manifest.at()),
                manifest.version,
                value,
            );
            Ok(())
        })
    }

    /// The field's rendered copy at `manifest`'s version: every version is written with its copy,
    /// so one at another version is a broken store.
    pub(super) fn merge_rendered_read(
        &self,
        manifest: &crate::types::MergeFieldManifest,
        kind: crate::types::MergeFieldKind,
    ) -> Result<value::Value, StorageError> {
        if manifest.kind != kind {
            return Err(StorageError::Unsatisfiable(
                "merge field kind does not match its manifest".to_owned(),
            ));
        }
        if kind == crate::types::MergeFieldKind::Text {
            let table = self.store().def(&manifest.table)?;
            let shape = table
                .merge_fields
                .iter()
                .find(|field| field.field == manifest.field)
                .and_then(|field| field.shape.as_ref());
            return self.merge_projection_value(manifest, shape);
        }
        let identity = self.identity_key.read();
        let rendered = self
            .driver
            .keys(&mut |keys| keys.rendered_read(Place::new(&identity, &manifest.at())))?;
        match rendered {
            Some((version, value)) if version == manifest.version => Ok(value),
            _ => Err(StorageError::Unsatisfiable(format!(
                "{}.{} of {} has no rendered value at its version",
                manifest.table, manifest.field, manifest.row_id
            ))),
        }
    }
}
