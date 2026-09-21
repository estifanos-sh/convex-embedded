use super::{FieldAt, Scope};
use crate::store::{
    blob_at, direct_merge_effect_id, hex, int_at, json_decode, lock, merge_hydrated_field_key,
    merge_intent_needs_writer, optional_text_at, parse_json_row, read_json_path, sql, text_at,
    text_value, validate_merge_effect, validate_merge_repository_intent,
    validate_merge_repository_key, MergeDraftAuthority, MergeGroupDraft, MergeOp, MergeOperation,
    Sha256, StorageError, Txn, Value, READ_CAP,
};
use sha2::Digest;

#[cfg(any(test, feature = "testkit"))]
use crate::store::decode_merge_writer_record;
#[cfg(any(test, feature = "testkit"))]
use crate::store::lineage::InsertProvenance;
#[cfg(any(test, feature = "testkit"))]
use crate::store::merge_hydration_effects;
#[cfg(any(test, feature = "testkit"))]
use crate::store::merge_writer_key;
#[cfg(any(test, feature = "testkit"))]
use crate::store::MergeField;
#[cfg(any(test, feature = "testkit"))]
use crate::store::MergeGroupRequest;
#[cfg(any(test, feature = "testkit"))]
use crate::store::MergePublishedGroup;
#[cfg(any(test, feature = "testkit"))]
use crate::store::MergeWriterState;
#[cfg(any(test, feature = "testkit"))]
use crate::store::MERGE_WRITER_RECORD_BYTES;
#[cfg(any(test, feature = "testkit"))]
use merge::checkpoint::CausalScope;

#[derive(Clone, Copy)]
pub struct Merge<'a> {
    pub(super) scope: Scope<'a>,
}

impl<'a> Merge<'a> {
    #[must_use]
    pub fn manifest(&self) -> Manifest<'a> {
        Manifest { scope: self.scope }
    }

    #[must_use]
    pub fn checkpoint(&self) -> Checkpoint<'a> {
        Checkpoint { scope: self.scope }
    }

    #[must_use]
    pub fn effect(&self) -> Effect<'a> {
        Effect { scope: self.scope }
    }

    #[must_use]
    pub fn change(&self) -> Change<'a> {
        Change { scope: self.scope }
    }

    #[must_use]
    pub fn field(&self, at: FieldAt<'a>) -> Field<'a> {
        Field {
            scope: self.scope,
            at,
        }
    }

    #[must_use]
    pub fn intent(&self) -> Intent<'a> {
        Intent { scope: self.scope }
    }

    #[must_use]
    pub fn author(&self) -> Author<'a> {
        Author { scope: self.scope }
    }

    #[must_use]
    pub fn visibility(&self) -> Visibility<'a> {
        Visibility { scope: self.scope }
    }

    #[must_use]
    pub fn materialization(&self) -> Materialization<'a> {
        Materialization { scope: self.scope }
    }

    #[must_use]
    pub fn value(&self) -> ProjectedValue<'a> {
        ProjectedValue { scope: self.scope }
    }

    #[must_use]
    pub fn observation(&self) -> Observation<'a> {
        Observation { scope: self.scope }
    }

    #[must_use]
    pub fn materialized(&self) -> Materialized<'a> {
        Materialized { scope: self.scope }
    }

    #[cfg(any(test, feature = "testkit"))]
    #[must_use]
    pub fn lineage(&self) -> Lineage<'a> {
        Lineage { scope: self.scope }
    }

    #[cfg(any(test, feature = "testkit"))]
    #[must_use]
    pub fn writer(&self) -> Writer<'a> {
        Writer { scope: self.scope }
    }

    #[cfg(any(test, feature = "testkit"))]
    #[must_use]
    pub fn cache(&self) -> Cache<'a> {
        Cache { scope: self.scope }
    }

    #[cfg(any(test, feature = "testkit"))]
    #[must_use]
    pub fn probe(&self) -> MergeProbe<'a> {
        MergeProbe { scope: self.scope }
    }

    #[cfg(any(test, feature = "testkit"))]
    #[must_use]
    pub fn group(&self) -> Group<'a> {
        Group { scope: self.scope }
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn hydrations(&self) -> usize {
        self.scope.run(|txn| {
            txn.store()
                .hydrations
                .load(std::sync::atomic::Ordering::Relaxed)
        })
    }
}

#[derive(Clone, Copy)]
pub struct Manifest<'a> {
    pub(super) scope: Scope<'a>,
}

impl Manifest<'_> {
    pub fn read(
        &self,
        at: &FieldAt<'_>,
    ) -> Result<Option<crate::types::MergeFieldManifest>, StorageError> {
        self.scope.run(|txn| {
            let FieldAt {
                table,
                row_id,
                field,
            } = *at;
            txn.merge_manifest_read(table, row_id, field)
        })
    }

    pub fn write(&self, manifest: &crate::types::MergeFieldManifest) -> Result<(), StorageError> {
        self.scope.run(|txn| {
            if txn.atomic(|| txn.merge_manifest_write(manifest))? {
                lock(&txn.store().hydrated_field_cache).remove_field(
                    &manifest.table,
                    &manifest.row_id,
                    &manifest.field,
                );
            }
            Ok(())
        })
    }
}

#[derive(Clone, Copy)]
pub struct Checkpoint<'a> {
    pub(super) scope: Scope<'a>,
}

impl Checkpoint<'_> {
    pub fn read(
        &self,
        at: &FieldAt<'_>,
        epoch: i64,
    ) -> Result<Option<crate::types::MergeCheckpoint>, StorageError> {
        self.scope.run(|txn| {
            let FieldAt {
                table,
                row_id,
                field,
            } = *at;
            txn.merge_checkpoint_read(table, row_id, field, epoch)
        })
    }

    pub fn write(&self, checkpoint: &crate::types::MergeCheckpoint) -> Result<(), StorageError> {
        self.scope.run(|txn| {
            if txn.atomic(|| txn.merge_checkpoint_write(checkpoint))? {
                lock(&txn.store().hydrated_field_cache).remove_field(
                    &checkpoint.table,
                    &checkpoint.row_id,
                    &checkpoint.field,
                );
            }
            Ok(())
        })
    }
}

#[derive(Clone, Copy)]
pub struct Effect<'a> {
    pub(super) scope: Scope<'a>,
}

impl Effect<'_> {
    pub fn push(&self, effect: &crate::types::MergeEffectRecord) -> Result<(), StorageError> {
        self.scope.run(|txn| {
            txn.atomic(|| txn.merge_effect_append(effect))?;
            lock(&txn.store().hydrated_field_cache).remove_field(
                &effect.table,
                &effect.row_id,
                &effect.field,
            );
            Ok(())
        })
    }

    pub fn read(
        &self,
        at: &FieldAt<'_>,
        effect_id: &str,
    ) -> Result<Option<crate::types::MergeEffectRecord>, StorageError> {
        self.scope.run(|txn| {
            let FieldAt {
                table,
                row_id,
                field,
            } = *at;
            txn.merge_effect_read(table, row_id, field, effect_id)
        })
    }

    pub fn list(
        &self,
        at: &FieldAt<'_>,
        limit: usize,
    ) -> Result<Vec<crate::types::MergeEffectRecord>, StorageError> {
        self.scope.run(|txn| {
            let FieldAt {
                table,
                row_id,
                field,
            } = *at;
            Ok(txn
                .merge()
                .effect()
                .list_after(&FieldAt::new(table, row_id, field), 0, None, limit)?
                .entries)
        })
    }

    pub fn list_after(
        &self,
        at: &FieldAt<'_>,
        epoch: i64,
        after: Option<&crate::types::MergeEffectCursor>,
        limit: usize,
    ) -> Result<crate::types::MergeEffectPage, StorageError> {
        self.scope.run(|txn| {
            let FieldAt {
                table,
                row_id,
                field,
            } = *at;
            if limit == 0 || limit > READ_CAP {
                return Err(StorageError::Unsatisfiable(format!(
                    "merge effect page size {limit} outside 1..={READ_CAP}"
                )));
            }
            if epoch < 0 {
                return Err(StorageError::Unsatisfiable(
                    "merge effect epoch cannot be negative".to_owned(),
                ));
            }
            let manifest = txn
                .merge_manifest_read(table, row_id, field)?
                .ok_or_else(|| {
                    StorageError::Unsatisfiable("merge effect page has no manifest".to_owned())
                })?;
            if manifest.epoch != epoch {
                return Err(StorageError::Unsatisfiable(
                    "merge effect page epoch does not match its manifest".to_owned(),
                ));
            }
            let mut effects = Vec::with_capacity(limit.saturating_add(1));
            txn.driver.run_rows(
                sql::merge_state::read_merge_effects(),
                vec![
                    text_value(txn.identity_key),
                    text_value(table),
                    text_value(row_id),
                    text_value(field),
                    Value::from_i64(epoch),
                    Value::from_i64(after.map_or(0, |cursor| cursor.created_time)),
                    Value::from_i64(after.map_or(0, |cursor| cursor.created_time)),
                    text_value(after.map_or_else(String::new, |cursor| cursor.effect_id.clone())),
                    Value::from_i64(i64::try_from(limit.saturating_add(1)).unwrap_or(i64::MAX)),
                ],
                |row| {
                    let kind = crate::types::MergeFieldKind::parse_wire(&text_at(row, 2)?)
                        .ok_or_else(|| json_decode("merge effect kind"))?;
                    let status = crate::types::MergeEffectStatus::parse_wire(&text_at(row, 5)?)
                        .ok_or_else(|| json_decode("merge effect status"))?;
                    let intent = optional_text_at(row, 4)?
                        .map(|intent| {
                            serde_json::from_str(&intent).map_err(|error| StorageError::Decode {
                                expected: "merge effect intent JSON",
                                index: 4,
                                got: error.to_string(),
                            })
                        })
                        .transpose()?;
                    let effect = crate::types::MergeEffectRecord {
                        effect_id: text_at(row, 0)?,
                        actor_id: optional_text_at(row, 1)?,
                        table: table.to_owned(),
                        row_id: row_id.to_owned(),
                        field: field.to_owned(),
                        kind,
                        epoch,
                        payload: blob_at(row, 7)?,
                        hash: text_at(row, 3)?,
                        intent,
                        status,
                        append_cursor: optional_text_at(row, 6)?,
                        created_time: int_at(row, 8)?,
                    };
                    validate_merge_effect(&effect)?;
                    if effect.kind != manifest.kind {
                        return Err(StorageError::Unsatisfiable(
                            "merge effect repository kind does not match its manifest".to_owned(),
                        ));
                    }
                    effects.push(effect);
                    Ok(())
                },
            )?;
            let is_done = effects.len() <= limit;
            if !is_done {
                effects.pop();
            }
            let cursor = (!is_done).then(|| crate::types::MergeEffectCursor {
                created_time: effects.last().map_or(0, |effect| effect.created_time),
                effect_id: effects
                    .last()
                    .map_or_else(String::new, |effect| effect.effect_id.clone()),
                cursor: effects
                    .last()
                    .and_then(|effect| effect.append_cursor.clone())
                    .unwrap_or_default(),
            });
            Ok(crate::types::MergeEffectPage {
                entries: effects,
                cursor,
                is_done,
            })
        })
    }
}

#[derive(Clone, Copy)]
pub struct Change<'a> {
    pub(super) scope: Scope<'a>,
}

impl Change<'_> {
    pub fn list(
        &self,
        at: &FieldAt<'_>,
        limit: usize,
        cursor: Option<&str>,
    ) -> Result<crate::field::MergeChangePage, StorageError> {
        self.scope.run(|txn| {
            let FieldAt {
                table,
                row_id,
                field,
            } = *at;
            validate_merge_repository_key(table, row_id, field)?;
            txn.atomic(|| txn.merge_change_page_read(table, row_id, field, limit, cursor))
        })
    }

    pub fn cursor(&self, at: &FieldAt<'_>) -> Result<String, StorageError> {
        self.scope.run(|txn| {
            let FieldAt {
                table,
                row_id,
                field,
            } = *at;
            validate_merge_repository_key(table, row_id, field)?;
            txn.atomic(|| txn.merge_change_cursor_read(table, row_id, field))
        })
    }

    pub fn list_tokenized(
        &self,
        at: &FieldAt<'_>,
        limit: usize,
        cursor: Option<&str>,
    ) -> Result<crate::MergeTokenizedChangePage, StorageError> {
        self.scope.run(|txn| {
            let FieldAt {
                table,
                row_id,
                field,
            } = *at;
            validate_merge_repository_key(table, row_id, field)?;
            txn.atomic(|| txn.merge_tokenized_change_page_read(table, row_id, field, limit, cursor))
        })
    }
}

#[derive(Clone, Copy)]
pub struct Field<'a> {
    pub(super) scope: Scope<'a>,
    pub(super) at: FieldAt<'a>,
}

impl Field<'_> {
    pub fn value(
        &self,
        kind: crate::types::MergeFieldKind,
    ) -> Result<Option<crate::types::MergeProjectedValue>, StorageError> {
        self.scope.run(|txn| {
            let FieldAt {
                table,
                row_id: id,
                field,
            } = self.at;
            txn.merge_repository_value(table, id, field, kind)
                .map(|value| value.map(crate::types::MergeProjectedValue::from_json))
        })
    }

    #[cfg(any(test, feature = "testkit"))]
    pub fn hydrate(
        &self,
        max_effects: usize,
        max_bytes: usize,
    ) -> Result<Option<MergeField>, StorageError> {
        self.scope.run(|txn| {
            let FieldAt {
                table,
                row_id,
                field,
            } = self.at;
            if max_effects == 0 || max_effects > READ_CAP || max_bytes == 0 {
                return Err(StorageError::Unsatisfiable(
                    "merge hydration bounds must be positive and within the repository page limit"
                        .to_owned(),
                ));
            }
            let Some(manifest) = txn.merge_manifest_read(table, row_id, field)? else {
                return Ok(None);
            };
            let cache_key = crate::field::HydratedFieldKey {
                table: table.to_owned(),
                row_id: row_id.to_owned(),
                field: field.to_owned(),
                version: manifest.version,
            };
            if let Some(doc) = lock(&txn.store().hydrated_field_cache).get_mut(&cache_key) {
                return Ok(Some(doc.fork()));
            }
            let checkpoint = match &manifest.checkpoint {
                Some(reference) => {
                    let checkpoint = txn
                        .merge_checkpoint_read(table, row_id, field, manifest.epoch)?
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
                    Some(checkpoint)
                }
                None => None,
            };
            let effects = txn.merge().effect().list_after(
                &FieldAt::new(table, row_id, field),
                manifest.epoch,
                None,
                max_effects,
            )?;
            if !effects.is_done {
                return Err(StorageError::Unsatisfiable(
                    "merge hydration exceeds its effect bound".to_owned(),
                ));
            }
            let hydration_effects = merge_hydration_effects(checkpoint.as_ref(), effects.entries)?;
            let bytes = checkpoint.as_ref().map_or(0, |value| value.bytes.len())
                + hydration_effects
                    .iter()
                    .map(|effect| effect.payload.len())
                    .sum::<usize>();
            let doc = crate::field::hydrate_field(
                &manifest,
                checkpoint.as_ref(),
                &hydration_effects,
                max_effects,
                max_bytes,
            )?;
            lock(&txn.store().hydrated_field_cache).insert(cache_key, doc.fork(), bytes);
            Ok(Some(doc))
        })
    }

    pub fn has_pending(&self) -> Result<bool, StorageError> {
        self.scope.run(|txn| {
            let FieldAt {
                table,
                row_id,
                field,
            } = self.at;
            let Some(manifest) = txn.merge_manifest_read(table, row_id, field)? else {
                return Ok(false);
            };
            txn.merge_repository_has_pending(&manifest)
        })
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn forked(&self) -> Result<Option<MergeField>, StorageError> {
        self.scope.run(|txn| {
            let FieldAt {
                table,
                row_id,
                field,
            } = self.at;
            txn.atomic(|| {
                let definition = txn.store().def(table)?;
                let definition = definition
                    .merge_fields
                    .iter()
                    .find(|candidate| candidate.field == field)
                    .ok_or_else(|| {
                        StorageError::Unsatisfiable(format!("{table}.{field} is not a merge field"))
                    })?;
                let replica_id = txn.merge_fork_replica()?;
                txn.merge_forked_field(table, row_id, definition, &[], &replica_id)
            })
        })
    }
}

#[derive(Clone, Copy)]
pub struct Intent<'a> {
    pub(super) scope: Scope<'a>,
}

impl Intent<'_> {
    pub fn write(
        &self,
        at: &FieldAt<'_>,
        kind: crate::types::MergeFieldKind,
        op: &MergeOperation,
        now_ms: i64,
    ) -> Result<Vec<u8>, StorageError> {
        self.scope.run(|txn| {
            let FieldAt {
                table,
                row_id: id,
                field,
            } = *at;
            let replica_id = txn.ensure_replica_id()?;
            let seed = if txn.merge_manifest_read(table, id, field)?.is_none() {
                txn.read_plain_field_value(table, id, field)?
            } else {
                None
            };
            let intent = (kind != crate::types::MergeFieldKind::Doc)
                .then_some(seed)
                .flatten()
                .map_or_else(
                    || crate::types::MergeRepositoryIntentKind::Operation(op.clone()),
                    |seed| crate::types::MergeRepositoryIntentKind::SeededOperation {
                        operation: op.clone(),
                        seed,
                    },
                );
            let request = crate::types::MergeRepositoryIntent {
                effect_id: direct_merge_effect_id(now_ms, table, id, field, &intent)?,
                actor_id: hex(&replica_id),
                table: table.to_owned(),
                row_id: id.to_owned(),
                field: field.to_owned(),
                kind,
                intent,
                created_time: now_ms,
            };
            let reservation = merge_intent_needs_writer(&request.intent)
                .then(|| txn.merge_writer_reserve(&request))
                .transpose()?;
            Txn::merge_publish_fault_inject();
            let (effect, manifest, doc, bytes) =
                txn.atomic(|| txn.merge_repository_intent_apply(&request, reservation.as_ref()))?;
            lock(&txn.store().hydrated_field_cache).insert(
                merge_hydrated_field_key(&manifest),
                doc,
                bytes,
            );
            let effect = effect.ok_or_else(|| {
                StorageError::Unsatisfiable(
                    "merge repository intent produced an empty update".to_owned(),
                )
            })?;
            Ok(effect.payload)
        })
    }

    pub fn apply(
        &self,
        request: &crate::types::MergeRepositoryIntent,
    ) -> Result<Option<crate::types::MergeEffectRecord>, StorageError> {
        self.scope.run(|txn| {
            validate_merge_repository_intent(request)?;
            let reservation = merge_intent_needs_writer(&request.intent)
                .then(|| txn.merge_writer_reserve(request))
                .transpose()?;
            Txn::merge_publish_fault_inject();
            let (effect, manifest, doc, bytes) =
                txn.atomic(|| txn.merge_repository_intent_apply(request, reservation.as_ref()))?;
            lock(&txn.store().hydrated_field_cache).insert(
                merge_hydrated_field_key(&manifest),
                doc,
                bytes,
            );
            Ok(effect)
        })
    }
}

#[derive(Clone, Copy)]
pub struct Author<'a> {
    pub(super) scope: Scope<'a>,
}

impl Author<'_> {
    pub fn open(
        &self,
        request: crate::field::MergeFieldAuthorRequest,
    ) -> Result<crate::field::MergeFieldDraft, StorageError> {
        self.scope.run(|txn| {
            let field = txn.store().merge_author_field(request)?;
            let scope =
                txn.atomic(|| txn.merge_lineage_ensure(&field.table, &field.row_id, &field.field))?;
            let inner = txn.merge_field_author_open(field)?;
            if i64::try_from(scope.epoch).ok()
                != inner.authority.as_ref().map(|authority| authority.epoch)
            {
                return Err(StorageError::Unsatisfiable(
                    "merge field lineage epoch changed during reservation".to_owned(),
                ));
            }
            crate::field::MergeFieldDraft::new(scope, inner)
        })
    }

    pub fn execute(
        &self,
        request: crate::field::MergeFieldAuthorRequest,
        plan: crate::field::MergeAuthorPlan,
    ) -> Result<crate::field::MergeAuthorExecution, StorageError> {
        self.scope.run(|txn| {
            let field = txn.store().merge_author_field(request)?;
            let (result, encoded) = txn.atomic(|| {
                let scope = txn.merge_lineage_ensure(&field.table, &field.row_id, &field.field)?;
                let reservation = txn.merge_writer_reserve_field_in_transaction(
                    &field.table,
                    &field.row_id,
                    &field.field,
                    field.kind,
                )?;
                let inner = txn.merge_field_author_open_reserved(field, &reservation, false)?;
                if i64::try_from(scope.epoch).ok()
                    != inner.authority.as_ref().map(|authority| authority.epoch)
                {
                    return Err(StorageError::Unsatisfiable(
                        "merge field lineage epoch changed during reservation".to_owned(),
                    ));
                }
                let mut draft = crate::field::MergeFieldDraft::for_execution(scope, inner);
                let result = draft.execute_plan(plan)?;
                let (scope, inner) = draft.into_parts();
                let MergeGroupDraft {
                    authority, author, ..
                } = inner;
                let MergeDraftAuthority {
                    field,
                    epoch,
                    store_instance,
                    generation,
                    ..
                } = authority.ok_or_else(|| {
                    StorageError::Unsatisfiable(
                        "merge draft capsule has no store authority".to_owned(),
                    )
                })?;
                if store_instance != txn.store().instance || generation != txn.driver.generation() {
                    return Err(StorageError::Unsatisfiable(
                        "merge group draft belongs to another store generation".to_owned(),
                    ));
                }
                let manifest = txn
                    .merge_manifest_read(&field.table, &field.row_id, &field.field)?
                    .ok_or_else(|| {
                        StorageError::Unsatisfiable(
                            "merge group encoding has no manifest".to_owned(),
                        )
                    })?;
                if manifest.kind != field.kind || manifest.epoch != epoch {
                    return Err(StorageError::Unsatisfiable(
                        "merge group encoding no longer matches its field epoch".to_owned(),
                    ));
                }
                let authored = author.finish().map_err(StorageError::from)?;
                let encoded = crate::field::MergeEncodedGroup::new(
                    crate::field::group_token(scope, &authored.group_id)?,
                    authored.frame().to_vec(),
                );
                Ok((result, encoded))
            })?;
            let group_id = encoded.group_id.clone();
            let update = encoded.into_update();
            Ok(crate::field::MergeAuthorExecution {
                group_id,
                result,
                update,
            })
        })
    }

    pub fn encode(
        &self,
        draft: crate::field::MergeFieldDraft,
    ) -> Result<crate::field::MergeEncodedGroup, StorageError> {
        self.scope.run(|txn| {
            let (scope, inner) = draft.into_parts();
            let MergeGroupDraft { authority, author } = inner;
            let MergeDraftAuthority {
                field,
                epoch,
                store_instance,
                generation,
                ..
            } = authority.ok_or_else(|| {
                StorageError::Unsatisfiable("merge draft capsule has no store authority".to_owned())
            })?;
            let authored = author.finish().map_err(StorageError::from)?;
            if store_instance != txn.store().instance || generation != txn.driver.generation() {
                return Err(StorageError::Unsatisfiable(
                    "merge group draft belongs to another store generation".to_owned(),
                ));
            }
            let manifest = txn
                .merge_manifest_read(&field.table, &field.row_id, &field.field)?
                .ok_or_else(|| {
                    StorageError::Unsatisfiable("merge group encoding has no manifest".to_owned())
                })?;
            if manifest.kind != field.kind || manifest.epoch != epoch {
                return Err(StorageError::Unsatisfiable(
                    "merge group encoding no longer matches its field epoch".to_owned(),
                ));
            }
            Ok(crate::field::MergeEncodedGroup::new(
                crate::field::group_token(scope, &authored.group_id)?,
                authored.frame().to_vec(),
            ))
        })
    }

    pub fn validate(
        &self,
        draft: crate::field::MergeFieldDraft,
        encoded: crate::field::MergeEncodedGroup,
    ) -> Result<crate::field::MergeEncodedGroup, StorageError> {
        self.scope.run(|txn| {
            let (scope, inner) = draft.into_parts();
            let MergeGroupDraft { authority, author } = inner;
            let MergeDraftAuthority {
                field,
                epoch,
                store_instance,
                generation,
                ..
            } = authority.ok_or_else(|| {
                StorageError::Unsatisfiable("merge draft capsule has no store authority".to_owned())
            })?;
            let (group_token, frame) = encoded.into_parts();
            if merge::token::GroupTokenValue::key(&group_token.bytes) != group_token.key {
                return Err(StorageError::Unsatisfiable(
                    "merge encoded group token is forged".to_owned(),
                ));
            }
            let token = merge::token::GroupTokenValue::decode(&group_token.bytes)
                .map_err(StorageError::Unsatisfiable)?;
            let expected_group_token = crate::field::group_token(scope, author.group_id())?;
            if group_token != expected_group_token
                || token.field_lineage_key != scope.lineage_key
                || token.epoch != scope.epoch
            {
                return Err(StorageError::Unsatisfiable(
                    "merge encoded group does not match its reserved scope".to_owned(),
                ));
            }
            let authored = author.replay(&frame).map_err(StorageError::from)?;
            if store_instance != txn.store().instance || generation != txn.driver.generation() {
                return Err(StorageError::Unsatisfiable(
                    "merge group draft belongs to another store generation".to_owned(),
                ));
            }
            let manifest = txn
                .merge_manifest_read(&field.table, &field.row_id, &field.field)?
                .ok_or_else(|| {
                    StorageError::Unsatisfiable("merge group validation has no manifest".to_owned())
                })?;
            if manifest.kind != field.kind || manifest.epoch != epoch {
                return Err(StorageError::Unsatisfiable(
                    "merge group validation no longer matches its field epoch".to_owned(),
                ));
            }
            Ok(crate::field::MergeEncodedGroup::new(
                crate::field::group_token(scope, &authored.group_id)?,
                authored.frame().to_vec(),
            ))
        })
    }
}

#[derive(Clone, Copy)]
pub struct Visibility<'a> {
    pub(super) scope: Scope<'a>,
}

impl Visibility<'_> {
    pub fn encode(
        &self,
        request: crate::field::MergeFieldAuthorRequest,
        target_group: &crate::field::MergeToken,
        visible: bool,
    ) -> Result<crate::field::MergeVisibilityGroup, StorageError> {
        self.scope.run(|txn| {
            let field = txn.store().merge_author_field(request)?;
            let scope =
                txn.atomic(|| txn.merge_lineage_ensure(&field.table, &field.row_id, &field.field))?;
            let reservation = txn.merge_writer_reserve_field(
                &field.table,
                &field.row_id,
                &field.field,
                field.kind,
            )?;
            let manifest = txn
                .merge_manifest_read(&field.table, &field.row_id, &field.field)?
                .ok_or_else(|| {
                    StorageError::Unsatisfiable(
                        "merge visibility reservation has no manifest".to_owned(),
                    )
                })?;
            if manifest.epoch != reservation.epoch
                || i64::try_from(scope.epoch).ok() != Some(manifest.epoch)
            {
                return Err(StorageError::Unsatisfiable(
                    "merge visibility reservation no longer matches its field epoch".to_owned(),
                ));
            }
            if merge::token::GroupTokenValue::key(&target_group.bytes) != target_group.key {
                return Err(StorageError::Unsatisfiable(
                    "merge visibility target token is forged".to_owned(),
                ));
            }
            let decoded = merge::token::GroupTokenValue::decode(&target_group.bytes)
                .map_err(StorageError::Unsatisfiable)?;
            if decoded.field_lineage_key != scope.lineage_key || decoded.epoch != scope.epoch {
                return Err(StorageError::Unsatisfiable(
                    "merge visibility target belongs to another field scope".to_owned(),
                ));
            }
            let target = decoded.group_id().map_err(StorageError::Unsatisfiable)?;
            let (doc, _) = txn.merge_repository_hydrate(&manifest)?;
            doc.with_materialized_engine(field.kind, |engine| {
                if engine.group(&target).ordinary() {
                    Ok(())
                } else {
                    Err(StorageError::Unsatisfiable(
                        "merge visibility target is not a prior ordinary group".to_owned(),
                    ))
                }
            })?;
            let actor = crate::field::actor_id_bytes(&reservation.actor_id).ok_or_else(|| {
                StorageError::Unsatisfiable("merge writer reservation actor is invalid".to_owned())
            })?;
            let epoch = doc.authoring_epoch(scope.epoch)?;
            let (context_root, context) = doc.author_context(field.kind, epoch)?;
            let authored = merge::AuthoredGroup::visibility(
                &merge::GroupHeader {
                    actor,
                    counter: reservation.counter,
                    epoch,
                    context_root,
                    context,
                },
                &target,
                visible,
            )
            .map_err(StorageError::from)?;
            doc.validate_group(field.kind, authored.frame())?;
            let operation_id = authored.operation_ids.first().ok_or_else(|| {
                StorageError::Unsatisfiable("merge visibility group is empty".to_owned())
            })?;
            Ok(crate::field::MergeVisibilityGroup::new(
                crate::field::group_token(scope, &authored.group_id)?,
                crate::field::operation_token(scope, operation_id)?,
                authored.frame().to_vec(),
            ))
        })
    }
}

#[derive(Clone, Copy)]
pub struct Materialization<'a> {
    pub(super) scope: Scope<'a>,
}

impl Materialization<'_> {
    pub fn read(
        &self,
        table: &str,
        row_id: &str,
        ops: &[MergeOp],
    ) -> Result<Vec<crate::types::MergeMaterialization>, StorageError> {
        self.scope.run(|txn| {
            let definition = txn.store().def(table)?;
            let replica_id = txn.merge_fork_replica()?;
            let mut values = Vec::with_capacity(definition.merge_fields.len());
            for field in &definition.merge_fields {
                let Some(doc) = txn.merge_forked_field(table, row_id, field, ops, &replica_id)?
                else {
                    continue;
                };
                let bytes = doc.checkpoint_bytes();
                values.push(crate::types::MergeMaterialization {
                    field: field.field.clone(),
                    kind: field.kind,
                    hash: hex(&Sha256::digest(&bytes)),
                    bytes,
                });
            }
            Ok(values)
        })
    }
}

#[derive(Clone, Copy)]
pub struct ProjectedValue<'a> {
    pub(super) scope: Scope<'a>,
}

impl ProjectedValue<'_> {
    pub fn read(
        &self,
        at: &FieldAt<'_>,
        ops: &[MergeOp],
    ) -> Result<Option<crate::types::MergeProjectedValue>, StorageError> {
        self.scope.run(|txn| {
            let FieldAt {
                table,
                row_id,
                field,
            } = *at;
            let definition = txn.store().def(table)?;
            let Some(definition) = definition
                .merge_fields
                .iter()
                .find(|candidate| candidate.field == field)
            else {
                return Err(StorageError::Unsatisfiable(format!(
                    "{table}.{field} is not a merge field"
                )));
            };
            let replica_id = txn.merge_fork_replica()?;
            txn.merge_forked_field(table, row_id, definition, ops, &replica_id)?
                .map(|doc| {
                    crate::field::merge_doc_value(&doc, definition.kind)
                        .map(crate::types::MergeProjectedValue::from_json)
                })
                .transpose()
        })
    }
}

#[derive(Clone, Copy)]
pub struct Observation<'a> {
    pub(super) scope: Scope<'a>,
}

impl Observation<'_> {
    pub fn read(
        &self,
        at: &FieldAt<'_>,
    ) -> Result<Option<crate::types::MergeObservation>, StorageError> {
        self.scope.run(|txn| {
            let FieldAt {
                table,
                row_id,
                field,
            } = *at;
            let definition = txn.store().def(table)?;
            let Some(definition) = definition
                .merge_fields
                .iter()
                .find(|candidate| candidate.field == field)
            else {
                return Err(StorageError::Unsatisfiable(format!(
                    "{table}.{field} is not a merge field"
                )));
            };
            let manifest = txn.merge_manifest_read(table, row_id, field)?;
            let replica_id = txn.merge_fork_replica()?;
            txn.merge_forked_field(table, row_id, definition, &[], &replica_id)?
                .map(|doc| {
                    Ok(crate::types::MergeObservation {
                        kind: definition.kind,
                        epoch: manifest.as_ref().map_or(0, |value| value.epoch),
                        version: manifest.as_ref().map_or(0, |value| value.version),
                        observation: doc.observation(definition.kind)?,
                    })
                })
                .transpose()
        })
    }
}

#[derive(Clone, Copy)]
pub struct Materialized<'a> {
    pub(super) scope: Scope<'a>,
}

impl Materialized<'_> {
    pub fn read(
        &self,
        at: &FieldAt<'_>,
        request: crate::MergeMaterializedReadRequest,
    ) -> Result<Option<crate::MergeMaterializedReadResult>, StorageError> {
        self.scope.run(|txn| {
            let FieldAt {
                table,
                row_id,
                field,
            } = *at;
            validate_merge_repository_key(table, row_id, field)?;
            txn.atomic(|| {
                let definition = txn.store().def(table)?;
                let definition = definition
                    .merge_fields
                    .iter()
                    .find(|candidate| candidate.field == field)
                    .ok_or_else(|| {
                        StorageError::Unsatisfiable(format!("{table}.{field} is not a merge field"))
                    })?;
                let manifest =
                    if let Some(manifest) = txn.merge_manifest_read(table, row_id, field)? {
                        manifest
                    } else {
                        if definition.optional {
                            return Ok(None);
                        }
                        let Some(stored) = txn.doc_data_read(table, row_id)? else {
                            return Ok(None);
                        };
                        let row = parse_json_row(&stored)?;
                        if read_json_path(&row, field).is_some() {
                            return Ok(None);
                        }
                        txn.merge_lineage_ensure(table, row_id, field)?;
                        txn.ensure_merge_manifest_for(table, row_id, field, definition.kind)?
                    };
                if manifest.kind != definition.kind {
                    return Err(StorageError::Unsatisfiable(
                        "merge field kind does not match its manifest".to_owned(),
                    ));
                }
                let scope = txn
                    .merge_lineage_scope(table, row_id, field)?
                    .ok_or_else(|| {
                        StorageError::Unsatisfiable(
                            "merge materialized read has no durable lineage".to_owned(),
                        )
                    })?;
                if i64::try_from(scope.epoch).ok() != Some(manifest.epoch) {
                    return Err(StorageError::Unsatisfiable(
                        "merge lineage epoch does not match its manifest".to_owned(),
                    ));
                }
                let cursor_key = txn.merge_materialized_cursor_key()?;
                let cache_key = merge_hydrated_field_key(&manifest);
                if let Some(result) = lock(&txn.store().hydrated_field_cache)
                    .get_mut(&cache_key)
                    .map(|cached| {
                        crate::field::MergeMaterializedReader::new(
                            cached,
                            definition.kind,
                            scope,
                            manifest.version,
                            cursor_key,
                        )
                        .execute(request.clone())
                    })
                {
                    return result.map(Some);
                }
                let (doc, bytes) = txn.merge_repository_hydrate(&manifest)?;
                lock(&txn.store().hydrated_field_cache).insert(cache_key, doc.fork(), bytes);
                crate::field::MergeMaterializedReader::new(
                    &doc,
                    definition.kind,
                    scope,
                    manifest.version,
                    cursor_key,
                )
                .execute(request)
                .map(Some)
            })
        })
    }
}

#[cfg(any(test, feature = "testkit"))]
#[derive(Clone, Copy)]
pub struct Lineage<'a> {
    pub(super) scope: Scope<'a>,
}

#[cfg(any(test, feature = "testkit"))]
impl Lineage<'_> {
    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn read(&self, at: &FieldAt<'_>) -> Result<Option<CausalScope>, StorageError> {
        self.scope.run(|txn| {
            let FieldAt {
                table,
                row_id,
                field,
            } = *at;
            validate_merge_repository_key(table, row_id, field)?;
            txn.atomic(|| txn.merge_lineage_scope(table, row_id, field))
        })
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn ensure(&self, at: &FieldAt<'_>) -> Result<CausalScope, StorageError> {
        self.scope.run(|txn| {
            let FieldAt {
                table,
                row_id,
                field,
            } = *at;
            validate_merge_repository_key(table, row_id, field)?;
            if !txn
                .store()
                .def(table)?
                .merge_fields
                .iter()
                .any(|entry| entry.field == field)
            {
                return Err(StorageError::Unsatisfiable(
                    "merge lineage targets undeclared field".into(),
                ));
            }
            txn.atomic(|| txn.merge_lineage_ensure(table, row_id, field))
        })
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn rekey(&self, table: &str, from: &str, to: &str) -> Result<(), StorageError> {
        self.scope
            .run(|txn| txn.atomic(|| txn.merge_lineage_rekey(table, from, to)))
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn provenance_write(
        &self,
        at: &FieldAt<'_>,
        identity_key: &[u8; 32],
        mutation_id: &str,
        insert_ordinal: u32,
    ) -> Result<(), StorageError> {
        self.scope.run(|txn| {
            let FieldAt {
                table,
                row_id,
                field,
            } = *at;
            validate_merge_repository_key(table, row_id, field)?;
            txn.atomic(|| {
                txn.merge_insert_provenance_write(
                    table,
                    row_id,
                    field,
                    &InsertProvenance {
                        identity_key: *identity_key,
                        mutation_id: mutation_id.to_owned(),
                        insert_ordinal,
                    },
                )
            })
        })
    }
}

#[cfg(any(test, feature = "testkit"))]
#[derive(Clone, Copy)]
pub struct Writer<'a> {
    pub(super) scope: Scope<'a>,
}

#[cfg(any(test, feature = "testkit"))]
impl Writer<'_> {
    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn read(
        &self,
        at: &FieldAt<'_>,
        epoch: i64,
    ) -> Result<Option<(Vec<u8>, String)>, StorageError> {
        self.scope.run(|txn| {
            let FieldAt {
                table,
                row_id,
                field,
            } = *at;
            txn.bootstrap_read(&merge_writer_key(
                &txn.identity_key.read(),
                table,
                row_id,
                field,
                epoch,
            ))?
            .map(|encoded| {
                decode_merge_writer_record(&encoded)?;
                let checksum =
                    u32::from_be_bytes(encoded[MERGE_WRITER_RECORD_BYTES..].try_into().map_err(
                        |_| StorageError::Unsatisfiable("merge writer state is corrupt".to_owned()),
                    )?);
                Ok((
                    encoded[..MERGE_WRITER_RECORD_BYTES].to_vec(),
                    format!("{checksum:08x}"),
                ))
            })
            .transpose()
        })
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn write(
        &self,
        at: &FieldAt<'_>,
        epoch: i64,
        actor: [u8; 16],
        next_counter: Option<u64>,
    ) -> Result<(), StorageError> {
        self.scope.run(|txn| {
            let FieldAt {
                table,
                row_id,
                field,
            } = *at;
            txn.atomic(|| {
                txn.merge_writer_state_write(
                    table,
                    row_id,
                    field,
                    epoch,
                    &MergeWriterState {
                        actor,
                        next_counter,
                    },
                )
            })
        })
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn read_raw(
        &self,
        at: &FieldAt<'_>,
        epoch: i64,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        self.scope.run(|txn| {
            let FieldAt {
                table,
                row_id,
                field,
            } = *at;
            txn.bootstrap_read(&merge_writer_key(
                &txn.identity_key.read(),
                table,
                row_id,
                field,
                epoch,
            ))
        })
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn write_raw(
        &self,
        at: &FieldAt<'_>,
        epoch: i64,
        encoded: &[u8],
    ) -> Result<(), StorageError> {
        self.scope.run(|txn| {
            let FieldAt {
                table,
                row_id,
                field,
            } = *at;
            let key = merge_writer_key(&txn.identity_key.read(), table, row_id, field, epoch);
            // Bytes written under the store stand for what a restart would read; the reserved state
            // yields to them the way it would to a reopen.
            lock(&txn.store().merge_writer_reserved).remove(&key);
            txn.atomic(|| txn.write_bootstrap(&key, encoded))
        })
    }
}

#[cfg(any(test, feature = "testkit"))]
#[derive(Clone, Copy)]
pub struct Cache<'a> {
    pub(super) scope: Scope<'a>,
}

#[cfg(any(test, feature = "testkit"))]
impl Cache<'_> {
    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn clear(&self) {
        self.scope.run(|txn| {
            lock(&txn.store().hydrated_field_cache).clear();
        });
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn len(&self) -> usize {
        self.scope
            .run(|txn| lock(&txn.store().hydrated_field_cache).len())
    }
}

#[cfg(any(test, feature = "testkit"))]
#[derive(Clone, Copy)]
pub struct MergeProbe<'a> {
    pub(super) scope: Scope<'a>,
}

#[cfg(any(test, feature = "testkit"))]
impl MergeProbe<'_> {
    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn transaction(&self) -> Result<(), StorageError> {
        self.scope.run(|txn| txn.atomic(|| Ok(())))
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn metadata(&self) -> Result<(), StorageError> {
        self.scope.run(|txn| {
            txn.atomic(|| {
                txn.merge_fork_replica()?;
                txn.merge_materialized_cursor_key()?;
                Ok(())
            })
        })
    }
}

#[cfg(any(test, feature = "testkit"))]
#[derive(Clone, Copy)]
pub struct Group<'a> {
    pub(super) scope: Scope<'a>,
}

#[cfg(any(test, feature = "testkit"))]
impl Group<'_> {
    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn begin(
        &self,
        request: MergeGroupRequest,
    ) -> Result<MergeGroupDraft, StorageError> {
        self.scope.run(|txn| {
            txn.store().validate_merge_group_request(&request)?;
            txn.merge_group_begin(request)
        })
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn publish(
        &self,
        draft: MergeGroupDraft,
    ) -> Result<MergePublishedGroup, StorageError> {
        self.scope.run(|txn| {
            let MergeGroupDraft { authority, author } = draft;
            let MergeDraftAuthority {
                field,
                publication,
                epoch,
                store_instance,
                generation,
            } = authority.ok_or_else(|| {
                StorageError::Unsatisfiable("merge draft capsule has no store authority".to_owned())
            })?;
            let publication = publication.ok_or_else(|| {
                StorageError::Unsatisfiable(
                    "encoded merge author drafts cannot publish outside a mutation".to_owned(),
                )
            })?;
            let authored = author.finish().map_err(StorageError::from)?;
            let frame = authored.frame().to_vec();
            let group_id = authored.group_id;
            #[cfg(any(test, feature = "testkit"))]
            let operation_ids = authored.operation_ids;
            Txn::merge_publish_fault_inject();
            let (manifest, doc, bytes) = txn.atomic(|| {
                if store_instance != txn.store().instance || generation != txn.driver.generation() {
                    return Err(StorageError::Unsatisfiable(
                        "merge group draft belongs to another store generation".to_owned(),
                    ));
                }
                let manifest = txn
                    .merge_manifest_read(&field.table, &field.row_id, &field.field)?
                    .ok_or_else(|| {
                        StorageError::Unsatisfiable(
                            "merge group publication has no manifest".to_owned(),
                        )
                    })?;
                if manifest.kind != field.kind || manifest.epoch != epoch {
                    return Err(StorageError::Unsatisfiable(
                        "merge group publication no longer matches its field epoch".to_owned(),
                    ));
                }
                let cache_key = merge_hydrated_field_key(&manifest);
                let (mut doc, prior_bytes) = lock(&txn.store().hydrated_field_cache)
                    .get_mut_with_bytes(&cache_key)
                    .map_or_else(
                        || txn.merge_repository_hydrate(&manifest),
                        |(cached, bytes)| Ok((cached.fork(), bytes)),
                    )?;
                let before = doc.fork();
                doc.admit(&frame)?;
                let effect = crate::types::MergeEffectRecord {
                    effect_id: publication.effect_id.clone(),
                    actor_id: Some(publication.actor_id.clone()),
                    table: field.table.clone(),
                    row_id: field.row_id.clone(),
                    field: field.field.clone(),
                    kind: field.kind,
                    epoch,
                    payload: frame.clone(),
                    hash: hex(&Sha256::digest(&frame)),
                    intent: Some(serde_json::json!({ "op": "group" })),
                    status: crate::types::MergeEffectStatus::Pending,
                    append_cursor: None,
                    created_time: publication.created_time,
                };
                txn.merge_effect_append(&effect)?;
                let mut next_manifest = manifest;
                next_manifest.advance()?;
                next_manifest.frontier = doc.frontier();
                txn.merge_manifest_write(&next_manifest)?;
                let change = crate::field::MergeChangeVersion::derive(
                    &before,
                    &doc,
                    field.kind,
                    next_manifest.epoch,
                    next_manifest.version,
                    crate::field::update_change_origin(
                        &frame,
                        merge::change::OriginSource::Authoring,
                    )?,
                )?;
                txn.merge_change_version_write(
                    &field.table,
                    &field.row_id,
                    &field.field,
                    field.kind,
                    &change,
                )?;
                Ok((next_manifest, doc, prior_bytes.saturating_add(frame.len())))
            })?;
            lock(&txn.store().hydrated_field_cache).insert(
                merge_hydrated_field_key(&manifest),
                doc,
                bytes,
            );
            Ok(MergePublishedGroup {
                group_id,
                #[cfg(any(test, feature = "testkit"))]
                operation_ids,
            })
        })
    }
}
