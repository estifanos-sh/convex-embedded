use super::FieldAt;
use super::{scoped, subviews};
use crate::store::{hex, MergeGroupDraft, MergeOp, Sha256, StorageError};
use sha2::Digest;

scoped! {
    Merge,
    Manifest,
    Checkpoint,
    Effect,
    Change,
    Author,
    Visibility,
    Materialization,
    ProjectedValue,
    Observation,
    Materialized,
}

subviews!(Merge {
    manifest: Manifest,
    checkpoint: Checkpoint,
    effect: Effect,
    change: Change,
    author: Author,
    visibility: Visibility,
    materialization: Materialization,
    value: ProjectedValue,
    observation: Observation,
    materialized: Materialized,
});

impl<'a> Merge<'a> {
    #[must_use]
    pub fn field(&self, at: FieldAt<'a>) -> Field<'a> {
        Field {
            store: self.store,
            at,
        }
    }
}

impl Manifest<'_> {
    /// Reclaim deleted rows' fields, one bounded slice per call; see `merge_manifests_clear`.
    pub fn clear(
        &self,
        after: Option<&crate::types::MergeManifestCursor>,
        limit: usize,
    ) -> Result<crate::types::MergeManifestClear, StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.merge_manifests_clear(after, limit)))
    }

    pub fn read(
        &self,
        at: &FieldAt<'_>,
    ) -> Result<Option<crate::types::MergeFieldManifest>, StorageError> {
        self.store.read(|txn| txn.merge_manifest_read(at))
    }
}

impl Checkpoint<'_> {
    pub fn read(
        &self,
        at: &FieldAt<'_>,
        epoch: i64,
    ) -> Result<Option<crate::types::MergeCheckpoint>, StorageError> {
        self.store.read(|txn| txn.merge_checkpoint_read(at, epoch))
    }
}

impl Effect<'_> {
    pub fn read(
        &self,
        at: &FieldAt<'_>,
        effect_id: &str,
    ) -> Result<Option<crate::types::MergeEffectRecord>, StorageError> {
        self.store.read(|txn| txn.merge_effect_read(at, effect_id))
    }

    pub fn list_after(
        &self,
        at: &FieldAt<'_>,
        epoch: i64,
        after: Option<&crate::types::MergeEffectCursor>,
        limit: usize,
    ) -> Result<crate::types::MergeEffectPage, StorageError> {
        self.store
            .read(|txn| txn.merge_effect_page_read(at, epoch, after, limit))
    }
}

impl Change<'_> {
    pub fn cursor(&self, at: &FieldAt<'_>) -> Result<String, StorageError> {
        self.store.read(|txn| {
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
        self.store.read(|txn| {
            FieldAt::decode(at)?;
            txn.atomic(|| txn.merge_tokenized_change_page_read(at, limit, cursor))
        })
    }
}

pub struct Field<'a> {
    pub(super) store: &'a crate::store::EmbeddedStore,
    pub(super) at: FieldAt<'a>,
}

impl Field<'_> {
    pub fn has_pending(&self) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            let Some(manifest) = txn.merge_manifest_read(&self.at)? else {
                return Ok(false);
            };
            txn.merge_repository_has_pending(&manifest)
        })
    }
}

impl Author<'_> {
    pub fn execute(
        &self,
        request: crate::field::MergeFieldAuthorRequest,
        plan: crate::field::MergeAuthorPlan,
    ) -> Result<crate::field::MergeAuthorExecution, StorageError> {
        self.store.read(|txn| {
            let field = txn.store().merge_author_field(request)?;
            let (result, group_id, update) = txn.atomic(|| {
                // Nothing is authored into a row this store deleted, and no writer counter is
                // reserved for the attempt.
                if txn.merge_row_deleted(&field.at())? {
                    return Err(StorageError::Inadmissible(merge::Refusal::TargetNotLive));
                }
                let scope = txn.merge_lineage_ensure(&field.at())?;
                let bases = plan.bases(field.kind.root())?;
                if !bases.is_empty() {
                    let manifest = txn.merge_manifest_read(&field.at())?.ok_or_else(|| {
                        StorageError::Unsatisfiable(
                            "basis no longer names the slot's maximal contributions".to_owned(),
                        )
                    })?;
                    let cursor_key = txn.merge_materialized_cursor_key()?;
                    txn.merge_field_current_read(&manifest, |doc| {
                        let reader = crate::field::MergeMaterializedReader::new(
                            doc,
                            field.kind,
                            scope,
                            manifest.version,
                            cursor_key,
                        );
                        bases.iter().try_for_each(|basis| {
                            reader.basis_holds(
                                &basis.address,
                                basis.kind,
                                &basis.slot,
                                &basis.basis,
                            )
                        })
                    })?;
                }
                let reservation =
                    txn.merge_writer_reserve_field_in_transaction(&field.at(), field.kind)?;
                let kind = field.kind;
                let held = txn.merge_manifest_read(&field.at())?;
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
                let authored = author.finish().map_err(StorageError::from)?;
                if let Some(manifest) = &held {
                    txn.merge_field_current_read(manifest, |doc| {
                        doc.authorable_frame(kind, authored.frame())
                    })?;
                }
                if let Some(authority) = &authority {
                    txn.merge_member_check(&authority.field.at(), authored.frame())?;
                }
                txn.merge_draft_authority(authority, "encoding")?;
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
}

/// Who authors a mutation's next group on one field, and the scope its identities name.
pub struct MergeWriter {
    pub group: Vec<u8>,
    pub lineage: [u8; 32],
    pub epoch: i64,
}

impl Author<'_> {
    /// The group the field's writer authors next, reserved without spending its counter: a
    /// mutation names its edits' identities by it before it commits them.
    pub fn writer(
        &self,
        request: crate::field::MergeFieldAuthorRequest,
    ) -> Result<MergeWriter, StorageError> {
        self.store.read(|txn| {
            let field = txn.store().merge_author_field(request)?;
            txn.atomic(|| {
                if txn.merge_row_deleted(&field.at())? {
                    return Err(StorageError::Inadmissible(merge::Refusal::TargetNotLive));
                }
                let scope = txn.merge_lineage_ensure(&field.at())?;
                let epoch = match txn.merge_manifest_read(&field.at())? {
                    Some(manifest) => manifest.epoch,
                    None => i64::try_from(scope.epoch).map_err(|_| {
                        StorageError::Unsatisfiable("merge lineage epoch is invalid".to_owned())
                    })?,
                };
                let reservation = txn.merge_writer_reserve_at(&field.at(), epoch)?;
                Ok(MergeWriter {
                    group: reservation.group()?,
                    lineage: scope.lineage_key,
                    epoch: reservation.epoch,
                })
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
        self.store.read(|txn| {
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
            let decoded = target_group.group(scope).map_err(|refusal| {
                StorageError::Unsatisfiable(format!("merge visibility target token: {refusal}"))
            })?;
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
                let (context_root, witness) = doc.author_context(field.kind, epoch, &actor)?;
                let authored = merge::AuthoredGroup::visibility(
                    &merge::GroupHeader {
                        lineage: doc.lineage(),
                        actor,
                        counter: reservation.counter,
                        epoch,
                        context_root,
                        witness,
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
        self.store.read(|txn| {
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
        self.store.read(|txn| {
            let table = txn.store().def(at.table)?;
            let Some(definition) = table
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
                    let mut value = crate::field::merge_doc_value(
                        &doc,
                        definition.kind,
                        definition.shape.as_ref(),
                    )?;
                    txn.localize_ids(&table, at.field, &mut value)?;
                    crate::field::Bounds::checked(value)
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
        self.store.read(|txn| {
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
    ) -> Result<crate::MergeMaterializedReadResult, StorageError> {
        self.read_batch(at, vec![request])?
            .pop()
            .unwrap_or_else(|| {
                Err(StorageError::Unsatisfiable(
                    "read answered nothing".to_owned(),
                ))
            })
    }

    /// Reads of one field answered together: the field is resolved and its engine found once,
    /// and each request then answers or fails on its own. A document is read a block at a time,
    /// and the resolution costs more than a block's read.
    ///
    /// A field with no live state here — its row is not held, or was deleted and only its
    /// retained history remains, or an optional field was never set — refuses as
    /// `targetNotLive`, the verdict an authoring into it gets.
    pub fn read_batch(
        &self,
        at: &FieldAt<'_>,
        requests: Vec<crate::MergeMaterializedReadRequest>,
    ) -> Result<Vec<Result<crate::MergeMaterializedReadResult, StorageError>>, StorageError> {
        self.store.read(|txn| {
            FieldAt::decode(at)?;
            txn.atomic(|| {
                let not_live = || StorageError::Inadmissible(merge::Refusal::TargetNotLive);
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
                    if txn.merge_row_deleted(at)? {
                        return Err(not_live());
                    }
                    manifest
                } else {
                    if definition.optional {
                        return Err(not_live());
                    }
                    let Some(stored) = txn.doc_data_read(at.table, at.row_id)? else {
                        return Err(not_live());
                    };
                    if crate::data::Data::path(&stored, at.field).is_some() {
                        return txn.merge_seed_read(at, definition.kind, requests);
                    }
                    txn.ensure_merge_manifest_for(at, definition.kind)?
                };
                if manifest.kind != definition.kind {
                    return Err(StorageError::Unsatisfiable(
                        "merge field kind does not match its manifest".to_owned(),
                    ));
                }
                let scope = txn.merge_lineage_ensure(at)?;
                if i64::try_from(scope.epoch).ok() != Some(manifest.epoch) {
                    return Err(StorageError::Unsatisfiable(
                        "merge lineage epoch does not match its manifest".to_owned(),
                    ));
                }
                let cursor_key = txn.merge_materialized_cursor_key()?;
                // A text listed from its start, or read by scalar, is answered from its paged
                // projection when one describes this exact version; any refusal — a stale, missing
                // or corrupt page, a mark naming a container — falls back to hydrating the field.
                let texts = requests
                    .iter()
                    .map(crate::MergeMaterializedReadRequest::projected)
                    .collect::<Option<Vec<_>>>()
                    .filter(|texts| texts.windows(2).all(|pair| pair[0] == pair[1]));
                if let Some(&text) = texts
                    .as_ref()
                    .and_then(|texts| texts.first())
                    .filter(|_| crate::store::projection::paged_reads())
                {
                    if let Some(root) = txn.merge_projection_root(&manifest, text)? {
                        let store =
                            crate::store::projection::StoredPages::new(txn, &manifest, text);
                        let reader = crate::field::MergeMaterializedReader::paged(
                            &root,
                            &store,
                            scope,
                            manifest.version,
                            cursor_key,
                        );
                        let answers = requests
                            .iter()
                            .cloned()
                            .map(|request| reader.execute(request))
                            .collect::<Result<Vec<_>, StorageError>>();
                        if let Ok(answers) = answers {
                            return Ok(answers.into_iter().map(Ok).collect());
                        }
                    }
                }
                txn.merge_field_current_read(&manifest, |doc| {
                    let reader = crate::field::MergeMaterializedReader::new(
                        doc,
                        definition.kind,
                        scope,
                        manifest.version,
                        cursor_key,
                    );
                    Ok(requests
                        .into_iter()
                        .map(|request| reader.execute(request))
                        .collect())
                })
            })
        })
    }
}
