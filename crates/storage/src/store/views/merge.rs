use super::{scoped, subviews};
use super::{FieldAt, Scope};
use crate::store::{
    direct_merge_effect_id, hex, merge_hydrated_field_key, merge_intent_needs_writer,
    merge_publish_fault_inject, parse_json_row, read_json_path, MergeGroupDraft, MergeOp,
    MergeOperation, Sha256, StorageError,
};
use sha2::Digest;

#[cfg(any(test, feature = "testkit"))]
#[cfg(any(test, feature = "testkit"))]
use crate::store::lineage::InsertProvenance;
#[cfg(any(test, feature = "testkit"))]
#[cfg(any(test, feature = "testkit"))]
use crate::store::MergeField;
#[cfg(any(test, feature = "testkit"))]
use crate::store::MergeWriterState;
#[cfg(any(test, feature = "testkit"))]
#[cfg(any(test, feature = "testkit"))]
use merge::checkpoint::CausalScope;

scoped! {
    Merge,
    Manifest,
    Checkpoint,
    Effect,
    Change,
    Intent,
    Author,
    Visibility,
    Materialization,
    ProjectedValue,
    Observation,
    Materialized,
    #[cfg(any(test, feature = "testkit"))] Lineage,
    #[cfg(any(test, feature = "testkit"))] Writer,
    #[cfg(any(test, feature = "testkit"))] Cache,
    #[cfg(any(test, feature = "testkit"))] MergeProbe,
}

subviews!(Merge {
    manifest: Manifest,
    checkpoint: Checkpoint,
    effect: Effect,
    change: Change,
    intent: Intent,
    author: Author,
    visibility: Visibility,
    materialization: Materialization,
    value: ProjectedValue,
    observation: Observation,
    materialized: Materialized,
    #[cfg(any(test, feature = "testkit"))]
    lineage: Lineage,
    #[cfg(any(test, feature = "testkit"))]
    writer: Writer,
    #[cfg(any(test, feature = "testkit"))]
    cache: Cache,
    #[cfg(any(test, feature = "testkit"))]
    probe: MergeProbe,
});

impl<'a> Merge<'a> {
    #[must_use]
    pub fn field(&self, at: FieldAt<'a>) -> Field<'a> {
        Field {
            scope: self.scope,
            at,
        }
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

impl Manifest<'_> {
    pub fn read(
        &self,
        at: &FieldAt<'_>,
    ) -> Result<Option<crate::types::MergeFieldManifest>, StorageError> {
        self.scope.run(|txn| txn.merge_manifest_read(at))
    }

    pub fn write(&self, manifest: &crate::types::MergeFieldManifest) -> Result<(), StorageError> {
        self.scope.run(|txn| {
            if txn.atomic(|| txn.merge_manifest_write(manifest))? {
                txn.store().hydrated_field_cache.lock().remove_field(
                    &manifest.table,
                    &manifest.row_id,
                    &manifest.field,
                );
            }
            Ok(())
        })
    }
}

impl Checkpoint<'_> {
    pub fn read(
        &self,
        at: &FieldAt<'_>,
        epoch: i64,
    ) -> Result<Option<crate::types::MergeCheckpoint>, StorageError> {
        self.scope.run(|txn| txn.merge_checkpoint_read(at, epoch))
    }

    pub fn write(&self, checkpoint: &crate::types::MergeCheckpoint) -> Result<(), StorageError> {
        self.scope.run(|txn| {
            if txn.atomic(|| txn.merge_checkpoint_write(checkpoint))? {
                txn.store().hydrated_field_cache.lock().remove_field(
                    &checkpoint.table,
                    &checkpoint.row_id,
                    &checkpoint.field,
                );
            }
            Ok(())
        })
    }
}

impl Effect<'_> {
    pub fn push(&self, effect: &crate::types::MergeEffectRecord) -> Result<(), StorageError> {
        self.scope.run(|txn| {
            txn.atomic(|| txn.merge_effect_append(effect))?;
            txn.store().hydrated_field_cache.lock().remove_field(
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
        self.scope.run(|txn| txn.merge_effect_read(at, effect_id))
    }

    pub fn list(
        &self,
        at: &FieldAt<'_>,
        limit: usize,
    ) -> Result<Vec<crate::types::MergeEffectRecord>, StorageError> {
        self.scope
            .run(|txn| Ok(txn.merge_effect_page_read(at, 0, None, limit)?.entries))
    }

    pub fn list_after(
        &self,
        at: &FieldAt<'_>,
        epoch: i64,
        after: Option<&crate::types::MergeEffectCursor>,
        limit: usize,
    ) -> Result<crate::types::MergeEffectPage, StorageError> {
        self.scope
            .run(|txn| txn.merge_effect_page_read(at, epoch, after, limit))
    }
}

impl Change<'_> {
    pub fn list(
        &self,
        at: &FieldAt<'_>,
        limit: usize,
        cursor: Option<&str>,
    ) -> Result<crate::field::MergeChangePage, StorageError> {
        self.scope.run(|txn| {
            FieldAt::decode(at)?;
            txn.atomic(|| txn.merge_change_page_read(at, limit, cursor))
        })
    }

    pub fn cursor(&self, at: &FieldAt<'_>) -> Result<String, StorageError> {
        self.scope.run(|txn| {
            FieldAt::decode(at)?;
            txn.atomic(|| txn.merge_change_cursor_read(at))
        })
    }

    pub fn list_tokenized(
        &self,
        at: &FieldAt<'_>,
        limit: usize,
        cursor: Option<&str>,
    ) -> Result<crate::MergeTokenizedChangePage, StorageError> {
        self.scope.run(|txn| {
            FieldAt::decode(at)?;
            txn.atomic(|| txn.merge_tokenized_change_page_read(at, limit, cursor))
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
            txn.merge_repository_value(&self.at, kind)
                .map(|value| value.map(crate::types::MergeProjectedValue::decode))
        })
    }

    pub fn has_pending(&self) -> Result<bool, StorageError> {
        self.scope.run(|txn| {
            let Some(manifest) = txn.merge_manifest_read(&self.at)? else {
                return Ok(false);
            };
            txn.merge_repository_has_pending(&manifest)
        })
    }

    #[cfg(any(test, feature = "testkit"))]
    pub fn forked(&self) -> Result<Option<MergeField>, StorageError> {
        self.scope.run(|txn| {
            txn.merge_manifest_read(&self.at)?
                .map(|manifest| txn.merge_field_current_read(&manifest, |doc| Ok(doc.fork())))
                .transpose()
        })
    }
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
            let replica_id = txn.ensure_replica_id()?;
            let seed = if txn.merge_manifest_read(at)?.is_none() {
                txn.read_plain_field_value(at.table, at.row_id, at.field)?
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
                effect_id: direct_merge_effect_id(now_ms, at, &intent)?,
                actor_id: hex(&replica_id),
                table: at.table.to_owned(),
                row_id: at.row_id.to_owned(),
                field: at.field.to_owned(),
                kind,
                intent,
                created_time: now_ms,
            };
            let reservation = merge_intent_needs_writer(&request.intent)
                .then(|| txn.merge_writer_reserve(&request))
                .transpose()?;
            merge_publish_fault_inject();
            let (effect, manifest, doc, bytes) =
                txn.atomic(|| txn.merge_repository_intent_apply(&request, reservation.as_ref()))?;
            txn.store().hydrated_field_cache.lock().insert(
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
            crate::types::MergeRepositoryIntent::decode(request)?;
            let reservation = merge_intent_needs_writer(&request.intent)
                .then(|| txn.merge_writer_reserve(request))
                .transpose()?;
            merge_publish_fault_inject();
            let (effect, manifest, doc, bytes) =
                txn.atomic(|| txn.merge_repository_intent_apply(request, reservation.as_ref()))?;
            txn.store().hydrated_field_cache.lock().insert(
                merge_hydrated_field_key(&manifest),
                doc,
                bytes,
            );
            Ok(effect)
        })
    }
}

impl Author<'_> {
    pub fn open(
        &self,
        request: crate::field::MergeFieldAuthorRequest,
    ) -> Result<crate::field::MergeFieldDraft, StorageError> {
        self.scope.run(|txn| {
            let field = txn.store().merge_author_field(request)?;
            let scope = txn.atomic(|| txn.merge_lineage_ensure(&field.at()))?;
            let inner = txn.merge_field_author_open(field)?;
            if i64::try_from(scope.epoch).ok()
                != inner.authority.as_ref().map(|authority| authority.epoch)
            {
                return Err(StorageError::Unsatisfiable(
                    "merge field lineage epoch changed during reservation".to_owned(),
                ));
            }
            Ok(crate::field::MergeFieldDraft::new(scope, inner))
        })
    }

    pub fn execute(
        &self,
        request: crate::field::MergeFieldAuthorRequest,
        plan: crate::field::MergeAuthorPlan,
    ) -> Result<crate::field::MergeAuthorExecution, StorageError> {
        self.scope.run(|txn| {
            let field = txn.store().merge_author_field(request)?;
            let (result, group_id, update) = txn.atomic(|| {
                let scope = txn.merge_lineage_ensure(&field.at())?;
                let reservation =
                    txn.merge_writer_reserve_field_in_transaction(&field.at(), field.kind)?;
                let inner = txn.merge_field_author_open_reserved(field, &reservation)?;
                if i64::try_from(scope.epoch).ok()
                    != inner.authority.as_ref().map(|authority| authority.epoch)
                {
                    return Err(StorageError::Unsatisfiable(
                        "merge field lineage epoch changed during reservation".to_owned(),
                    ));
                }
                let mut draft = crate::field::MergeFieldDraft::new(scope, inner);
                let result = draft.execute_plan(plan)?;
                let (scope, inner) = draft.into_parts();
                let MergeGroupDraft { authority, author } = inner;
                txn.merge_draft_authority(authority, "encoding")?;
                let authored = author.finish().map_err(StorageError::from)?;
                Ok((
                    result,
                    crate::field::group_token(scope, &authored.group_id)?,
                    authored.frame().to_vec(),
                ))
            })?;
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
            let authored = author.finish().map_err(StorageError::from)?;
            txn.merge_draft_authority(authority, "encoding")?;
            Ok(crate::field::MergeEncodedGroup {
                group_id: crate::field::group_token(scope, &authored.group_id)?,
                update: authored.frame().to_vec(),
            })
        })
    }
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
            let scope = txn.atomic(|| txn.merge_lineage_ensure(&field.at()))?;
            let reservation = txn.merge_writer_reserve_field(&field.at(), field.kind)?;
            let manifest = txn.merge_manifest_read(&field.at())?.ok_or_else(|| {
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
            let actor = crate::field::actor_id_bytes(&reservation.actor_id).ok_or_else(|| {
                StorageError::Unsatisfiable("merge writer reservation actor is invalid".to_owned())
            })?;
            let authored = txn.merge_field_current_read(&manifest, |doc| {
                doc.with_materialized_engine(field.kind, |engine| {
                    if engine.group(&target).ordinary() {
                        Ok(())
                    } else {
                        Err(StorageError::Unsatisfiable(
                            "merge visibility target is not a prior ordinary group".to_owned(),
                        ))
                    }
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
                Ok(authored)
            })?;
            let operation_id = authored.operation_ids.first().ok_or_else(|| {
                StorageError::Unsatisfiable("merge visibility group is empty".to_owned())
            })?;
            Ok(crate::field::MergeVisibilityGroup {
                group_id: crate::field::group_token(scope, &authored.group_id)?,
                operation_id: crate::field::identity_token(
                    scope,
                    merge::token::IdentityKind::Operation,
                    operation_id,
                )?,
                update: authored.frame().to_vec(),
            })
        })
    }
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

impl ProjectedValue<'_> {
    pub fn read(
        &self,
        at: &FieldAt<'_>,
        ops: &[MergeOp],
    ) -> Result<Option<crate::types::MergeProjectedValue>, StorageError> {
        self.scope.run(|txn| {
            let definition = txn.store().def(at.table)?;
            let Some(definition) = definition
                .merge_fields
                .iter()
                .find(|candidate| candidate.field == at.field)
            else {
                return Err(StorageError::Unsatisfiable(format!(
                    "{}.{} is not a merge field",
                    at.table, at.field
                )));
            };
            let replica_id = txn.merge_fork_replica()?;
            txn.merge_forked_field(at.table, at.row_id, definition, ops, &replica_id)?
                .map(|doc| {
                    crate::field::merge_doc_value(&doc, definition.kind)
                        .map(crate::types::MergeProjectedValue::decode)
                })
                .transpose()
        })
    }
}

impl Observation<'_> {
    pub fn read(
        &self,
        at: &FieldAt<'_>,
    ) -> Result<Option<crate::types::MergeObservation>, StorageError> {
        self.scope.run(|txn| {
            let definition = txn.store().def(at.table)?;
            let Some(definition) = definition
                .merge_fields
                .iter()
                .find(|candidate| candidate.field == at.field)
            else {
                return Err(StorageError::Unsatisfiable(format!(
                    "{}.{} is not a merge field",
                    at.table, at.field
                )));
            };
            let manifest = txn.merge_manifest_read(at)?;
            let replica_id = txn.merge_fork_replica()?;
            txn.merge_forked_field(at.table, at.row_id, definition, &[], &replica_id)?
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

impl Materialized<'_> {
    pub fn read(
        &self,
        at: &FieldAt<'_>,
        request: crate::MergeMaterializedReadRequest,
    ) -> Result<Option<crate::MergeMaterializedReadResult>, StorageError> {
        self.scope.run(|txn| {
            FieldAt::decode(at)?;
            txn.atomic(|| {
                let definition = txn.store().def(at.table)?;
                let definition = definition
                    .merge_fields
                    .iter()
                    .find(|candidate| candidate.field == at.field)
                    .ok_or_else(|| {
                        StorageError::Unsatisfiable(format!(
                            "{}.{} is not a merge field",
                            at.table, at.field
                        ))
                    })?;
                let manifest = if let Some(manifest) = txn.merge_manifest_read(at)? {
                    manifest
                } else {
                    if definition.optional {
                        return Ok(None);
                    }
                    let Some(stored) = txn.doc_data_read(at.table, at.row_id)? else {
                        return Ok(None);
                    };
                    let row = parse_json_row(&stored)?;
                    if read_json_path(&row, at.field).is_some() {
                        return Ok(None);
                    }
                    txn.merge_lineage_ensure(at)?;
                    txn.ensure_merge_manifest_for(at, definition.kind)?
                };
                if manifest.kind != definition.kind {
                    return Err(StorageError::Unsatisfiable(
                        "merge field kind does not match its manifest".to_owned(),
                    ));
                }
                let scope = txn.merge_lineage_scope(at)?.ok_or_else(|| {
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
                txn.merge_field_current_read(&manifest, |doc| {
                    crate::field::MergeMaterializedReader::new(
                        doc,
                        definition.kind,
                        scope,
                        manifest.version,
                        cursor_key,
                    )
                    .execute(request)
                })
                .map(Some)
            })
        })
    }
}

#[cfg(any(test, feature = "testkit"))]
impl Lineage<'_> {
    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn read(&self, at: &FieldAt<'_>) -> Result<Option<CausalScope>, StorageError> {
        self.scope.run(|txn| {
            FieldAt::decode(at)?;
            txn.atomic(|| txn.merge_lineage_scope(at))
        })
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn ensure(&self, at: &FieldAt<'_>) -> Result<CausalScope, StorageError> {
        self.scope.run(|txn| {
            FieldAt::decode(at)?;
            if !txn
                .store()
                .def(at.table)?
                .merge_fields
                .iter()
                .any(|entry| entry.field == at.field)
            {
                return Err(StorageError::Unsatisfiable(
                    "merge lineage targets undeclared field".into(),
                ));
            }
            txn.atomic(|| txn.merge_lineage_ensure(at))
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
            FieldAt::decode(at)?;
            txn.atomic(|| {
                txn.merge_insert_provenance_write(
                    at,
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
impl Writer<'_> {
    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn read(
        &self,
        at: &FieldAt<'_>,
        epoch: i64,
    ) -> Result<Option<(Vec<u8>, String)>, StorageError> {
        self.scope.run(|txn| {
            txn.bootstrap_read(&MergeWriterState::key(&txn.identity_key.read(), at, epoch))?
                .map(|encoded| {
                    MergeWriterState::decode(&encoded)?;
                    let checksum = u32::from_be_bytes(
                        encoded[crate::store::writer_state::RECORD_BYTES..]
                            .try_into()
                            .map_err(|_| {
                                StorageError::Unsatisfiable(
                                    "merge writer state is corrupt".to_owned(),
                                )
                            })?,
                    );
                    Ok((
                        encoded[..crate::store::writer_state::RECORD_BYTES].to_vec(),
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
            txn.atomic(|| {
                txn.merge_writer_state_write(
                    at,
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
            txn.bootstrap_read(&MergeWriterState::key(&txn.identity_key.read(), at, epoch))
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
            let key = MergeWriterState::key(&txn.identity_key.read(), at, epoch);
            // Bytes written under the store stand for what a restart would read; the reserved state
            // yields to them the way it would to a reopen.
            txn.store().merge_writer_reserved.lock().remove(&key);
            txn.atomic(|| txn.write_bootstrap(&key, encoded))
        })
    }
}

#[cfg(any(test, feature = "testkit"))]
impl Cache<'_> {
    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn clear(&self) {
        self.scope.run(|txn| {
            txn.store().hydrated_field_cache.lock().clear();
        });
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn len(&self) -> usize {
        self.scope
            .run(|txn| txn.store().hydrated_field_cache.lock().len())
    }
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
