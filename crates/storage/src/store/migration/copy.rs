use crate::keyspace::bootstrap::CopyState;
use crate::keyspace::record::{Record, Values};
use crate::keyspace::replicas::ReplicaRecord;
use crate::store::{
    origin_record_check, FieldAt, MigrationStep, OriginCursor, OriginRecord, StorageError,
    StoreSchema, Txn, ORIGIN_FLAG_DISCARDED, ORIGIN_FLAG_QUARANTINED,
};
use crate::types::{Origin, OriginKind};

#[derive(Debug, Default)]
pub(in crate::store) struct CandidateMergeCursor {
    pub(in crate::store) identity_key: String,
    pub(in crate::store) table: String,
    pub(in crate::store) row_id: String,
    pub(in crate::store) field: String,
    pub(in crate::store) effect_id: Vec<u8>,
    /// While checkpoints copy, the chunks of the checkpoint after this one already copied, of
    /// the image `effect_id` names: an image larger than a step is carried across steps, its head
    /// written with its last chunk.
    pub(in crate::store) chunks: u64,
}

impl CandidateMergeCursor {
    pub(in crate::store) fn encode(&self) -> Vec<u8> {
        Record::default()
            .text(&self.identity_key)
            .text(&self.table)
            .text(&self.row_id)
            .text(&self.field)
            .bytes(&self.effect_id)
            .int(self.chunks.cast_signed())
            .into_bytes()
    }

    fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        Ok(Self {
            identity_key: values.text()?,
            table: values.text()?,
            row_id: values.text()?,
            field: values.text()?,
            effect_id: values.bytes()?.to_vec(),
            chunks: values.int()?.cast_unsigned(),
        })
    }
}

struct CandidateReplica {
    identity_key: String,
    replica: ReplicaRecord,
}

/// A checkpoint a copy step carries to the candidate: where it is, its head, the chunks it
/// carries from ordinal `from`, and whether they end its image.
struct CopiedCheckpoint {
    table: String,
    row_id: String,
    field: String,
    head: crate::keyspace::merge::CheckpointHead,
    from: u64,
    chunks: Vec<Vec<u8>>,
    whole: bool,
    /// Whether the step found the checkpoint it was carrying on another image, and began again.
    restarted: bool,
}

impl CopiedCheckpoint {
    fn at(&self) -> FieldAt<'_> {
        FieldAt::new(&self.table, &self.row_id, &self.field)
    }
}

fn candidate_merge_checkpoint_cursor(checkpoint: &CopiedCheckpoint) -> CandidateMergeCursor {
    CandidateMergeCursor {
        identity_key: String::new(),
        table: checkpoint.table.clone(),
        row_id: checkpoint.row_id.clone(),
        field: checkpoint.field.clone(),
        effect_id: Vec::new(),
        chunks: 0,
    }
}

fn candidate_merge_manifest_cursor(
    manifest: &crate::types::MergeFieldManifest,
) -> CandidateMergeCursor {
    CandidateMergeCursor {
        identity_key: String::new(),
        table: manifest.table.clone(),
        row_id: manifest.row_id.clone(),
        field: manifest.field.clone(),
        effect_id: Vec::new(),
        chunks: 0,
    }
}

/// The field `target` declares for `manifest`, refusing one declared under another kind.
fn candidate_merge_declared<'t>(
    target: &'t StoreSchema,
    manifest: &crate::types::MergeFieldManifest,
    generation: i64,
) -> Result<Option<&'t crate::types::MergeFieldDef>, StorageError> {
    let Some(declared) = target
        .tables
        .iter()
        .find(|table| table.name == manifest.table)
        .and_then(|table| {
            table
                .merge_fields
                .iter()
                .find(|field| field.field == manifest.field)
        })
    else {
        return Ok(None);
    };
    if declared.kind == manifest.kind {
        return Ok(Some(declared));
    }
    Err(StorageError::IncompatibleStore(format!(
        "{}.{} on row {} holds {} merge state and generation {generation} declares it {}; a merge \
         field's kind cannot change while the field holds causal history. Declare the new kind \
         under a new field name and carry the value across in an ordinary replicated mutation \
         once the store is open, or remove this field's merge state first. The active store was \
         preserved.",
        manifest.table,
        manifest.field,
        manifest.row_id,
        manifest.kind.as_wire(),
        declared.kind.as_wire(),
    )))
}

fn candidate_merge_effect_cursor(effect: &crate::types::MergeEffectRecord) -> CandidateMergeCursor {
    CandidateMergeCursor {
        identity_key: String::new(),
        table: effect.table.clone(),
        row_id: effect.row_id.clone(),
        field: effect.field.clone(),
        effect_id: effect.effect_id.to_vec(),
        chunks: 0,
    }
}

impl Txn<'_> {
    pub(crate) fn candidate_origin_copy_step(
        &self,
        source_generation: i64,
        candidate_generation: i64,
    ) -> Result<MigrationStep, StorageError> {
        match self.candidate_copy_state_read()? {
            Some(CopyState::Origins | CopyState::Complete) => {}
            _ => return self.candidate_merge_copy_step(source_generation, candidate_generation),
        }
        if self.candidate_origin_copy_complete()? {
            return Ok(MigrationStep {
                done: true,
                records: 0,
            });
        }
        let cursor = self.candidate_origin_copy_cursor_read()?;
        let page = self.origin_page_read(source_generation, &cursor, usize::MAX)?;
        if page.is_empty() {
            self.atomic(|| {
                self.write_bootstrap(
                    crate::keyspace::bootstrap::CANDIDATE_COPY_STATE_KEY,
                    CopyState::Complete.bytes(),
                )?;
                self.bootstrap_delete(crate::keyspace::bootstrap::CANDIDATE_COPY_CURSOR_KEY)
            })?;
            return Ok(MigrationStep {
                done: false,
                records: 0,
            });
        }
        for record in &page {
            origin_record_check(record)?;
        }
        let Some(last) = page.last() else {
            return Ok(MigrationStep {
                done: true,
                records: 0,
            });
        };
        let next = OriginCursor {
            identity_key: last.identity_key.clone(),
            kind: last.kind,
            record_key: last.record_key.clone(),
        };
        let encoded = next.encode();
        let records = page.len();
        self.atomic(|| {
            for record in &page {
                self.origin_record_write(candidate_generation, record)?;
                self.candidate_blob_hold(candidate_generation, record)?;
            }
            self.write_bootstrap(
                crate::keyspace::bootstrap::CANDIDATE_COPY_CURSOR_KEY,
                &encoded,
            )
        })?;
        Ok(MigrationStep {
            done: false,
            records,
        })
    }

    /// Holds the bytes a copied file names for the candidate, in the commit that copies its
    /// record, so a delete in the source generation before activation never drops them.
    fn candidate_blob_hold(
        &self,
        candidate_generation: i64,
        record: &OriginRecord,
    ) -> Result<(), StorageError> {
        if record.kind != OriginKind::Blob as i64
            || record.flags & (ORIGIN_FLAG_QUARANTINED | ORIGIN_FLAG_DISCARDED) != 0
        {
            return Ok(());
        }
        let Origin::Blob { metadata, .. } = Origin::decode(record.kind, &record.payload)? else {
            return Ok(());
        };
        let sha256 =
            crate::store::content::sha256_hex_decode(&metadata.sha256).ok_or_else(|| {
                StorageError::IncompatibleStore("a copied file names no digest".to_owned())
            })?;
        self.file_hold(
            candidate_generation,
            &record.identity_key,
            &metadata.storage_id,
            &sha256,
        )
    }

    fn candidate_merge_copy_step(
        &self,
        source_generation: i64,
        candidate_generation: i64,
    ) -> Result<MigrationStep, StorageError> {
        let phase = self.candidate_merge_copy_phase_read()?;
        let cursor = self.candidate_merge_copy_cursor_read()?;
        let source = self.driver.generation();
        if source != source_generation {
            return Err(StorageError::Unsatisfiable(
                "candidate merge copy must read the active source generation".to_owned(),
            ));
        }
        match phase {
            CopyState::Checkpoints => self.candidate_checkpoints_copy_step(
                source_generation,
                candidate_generation,
                &cursor,
            ),
            CopyState::Manifests => self.candidate_merge_manifests_copy(
                &cursor,
                source_generation,
                candidate_generation,
            ),
            CopyState::Effects => {
                let page = self.candidate_merge_effects_read(&cursor)?;
                let Some(last) = page.last() else {
                    return self.candidate_merge_copy_phase_advance(CopyState::Replicas);
                };
                let next = candidate_merge_effect_cursor(last);
                self.driver.generation_write(candidate_generation);
                let written = self.atomic(|| {
                    for effect in &page {
                        self.merge_effect_copy(effect)?;
                    }
                    self.candidate_merge_copy_cursor_write(&next, CopyState::Effects)
                });
                self.driver.generation_write(source_generation);
                written?;
                Ok(MigrationStep {
                    done: false,
                    records: page.len(),
                })
            }
            CopyState::Replicas => {
                self.candidate_replicas_copy_step(source_generation, candidate_generation, &cursor)
            }
            CopyState::Pending | CopyState::Origins | CopyState::Complete => {
                unreachable!("candidate merge copy phase was validated")
            }
        }
    }

    /// Copies a page of manifests into the candidate, each with the value its field renders as the
    /// candidate declares it, rendered here in the source, where the field's history is.
    fn candidate_merge_manifests_copy(
        &self,
        cursor: &CandidateMergeCursor,
        source_generation: i64,
        candidate_generation: i64,
    ) -> Result<MigrationStep, StorageError> {
        let page = self.candidate_merge_manifests_read(cursor)?;
        let Some(last) = page.last() else {
            return self.candidate_merge_copy_phase_advance(CopyState::Effects);
        };
        let next = candidate_merge_manifest_cursor(last);
        self.driver.generation_write(candidate_generation);
        let target = self.stored_schema_manifest();
        self.driver.generation_write(source_generation);
        let target = target?.ok_or_else(|| {
            StorageError::IncompatibleStore(
                "the candidate generation has no stored schema manifest; the active store was preserved"
                    .to_owned(),
            )
        })?;
        // A root text's rendered copy is its projection, built in the candidate from the field;
        // every other field's is its value.
        let rendered = page
            .iter()
            .map(|manifest| {
                candidate_merge_declared(&target, manifest, candidate_generation)?
                    .map(|field| {
                        let doc = self.merge_repository_hydrate(manifest)?;
                        if manifest.kind == crate::types::MergeFieldKind::Text {
                            return Ok(Err(doc));
                        }
                        crate::field::merge_doc_value(&doc, manifest.kind, field.shape.as_ref())
                            .map(Ok)
                    })
                    .transpose()
            })
            .collect::<Result<Vec<_>, StorageError>>()?;
        self.driver.generation_write(candidate_generation);
        let written = self.atomic(|| {
            for (manifest, rendered) in page.iter().zip(&rendered) {
                self.merge_manifest_write(manifest)?;
                match rendered {
                    Some(Ok(value)) => self.merge_rendered_value_write(manifest, value)?,
                    Some(Err(doc)) => {
                        self.merge_projection_write(manifest, doc, false)?;
                    }
                    None => {}
                }
            }
            self.candidate_merge_copy_cursor_write(&next, CopyState::Manifests)
        });
        self.driver.generation_write(source_generation);
        written?;
        Ok(MigrationStep {
            done: false,
            records: page.len(),
        })
    }

    fn candidate_merge_copy_phase_advance(
        &self,
        phase: CopyState,
    ) -> Result<MigrationStep, StorageError> {
        self.atomic(|| {
            self.write_bootstrap(
                crate::keyspace::bootstrap::CANDIDATE_COPY_STATE_KEY,
                phase.bytes(),
            )?;
            self.bootstrap_delete(crate::keyspace::bootstrap::CANDIDATE_COPY_CURSOR_KEY)
        })?;
        Ok(MigrationStep {
            done: false,
            records: 0,
        })
    }

    /// The copy's state, or none before it starts; a value no state spells is refused.
    fn candidate_copy_state_read(&self) -> Result<Option<CopyState>, StorageError> {
        self.bootstrap_read(crate::keyspace::bootstrap::CANDIDATE_COPY_STATE_KEY)?
            .map(|bytes| {
                CopyState::decode(&bytes).ok_or_else(|| {
                    StorageError::IncompatibleStore(format!(
                        "candidate merge copy state is invalid: {}",
                        String::from_utf8_lossy(&bytes)
                    ))
                })
            })
            .transpose()
    }

    fn candidate_merge_copy_phase_read(&self) -> Result<CopyState, StorageError> {
        match self.candidate_copy_state_read()? {
            None | Some(CopyState::Pending) => Ok(CopyState::Checkpoints),
            Some(
                phase @ (CopyState::Checkpoints
                | CopyState::Manifests
                | CopyState::Effects
                | CopyState::Replicas),
            ) => Ok(phase),
            Some(phase @ (CopyState::Origins | CopyState::Complete)) => {
                Err(StorageError::IncompatibleStore(format!(
                    "candidate merge copy state is invalid: {}",
                    phase.text()
                )))
            }
        }
    }

    /// Copies the checkpoints past `cursor` a step's bytes at a time.
    fn candidate_checkpoints_copy_step(
        &self,
        source_generation: i64,
        candidate_generation: i64,
        cursor: &CandidateMergeCursor,
    ) -> Result<MigrationStep, StorageError> {
        let page = self.candidate_merge_checkpoints_read(cursor)?;
        let Some(last) = page.last() else {
            return self.candidate_merge_copy_phase_advance(CopyState::Manifests);
        };
        let mut next = page
            .iter()
            .rev()
            .find(|checkpoint| checkpoint.whole)
            .map_or_else(
                || CandidateMergeCursor {
                    table: cursor.table.clone(),
                    row_id: cursor.row_id.clone(),
                    field: cursor.field.clone(),
                    ..CandidateMergeCursor::default()
                },
                candidate_merge_checkpoint_cursor,
            );
        if !last.whole {
            next.chunks = last.from + last.chunks.len() as u64;
            next.effect_id = last.head.image.to_vec();
        }
        // The checkpoint a step left part copied took another image since: what was
        // copied of the one it held goes, and the new image is copied from its start.
        let abandoned = page
            .first()
            .filter(|first| first.restarted)
            .and_then(|_| <[u8; 16]>::try_from(cursor.effect_id.as_slice()).ok());
        let learned = page
            .iter()
            .map(|checkpoint| {
                checkpoint
                    .whole
                    .then(|| self.merge_learned_read(&checkpoint.at()))
                    .transpose()
            })
            .collect::<Result<Vec<_>, _>>()?;
        self.driver.generation_write(candidate_generation);
        let written = self.atomic(|| {
            let identity = self.identity_key.read();
            if let Some(image) = &abandoned {
                self.driver.keys(&mut |keys| {
                    keys.image_clear(&identity, image)?;
                    Ok(())
                })?;
            }
            for (checkpoint, learned) in page.iter().zip(&learned) {
                self.driver.keys(&mut |keys| {
                    for (ordinal, chunk) in (checkpoint.from..).zip(&checkpoint.chunks) {
                        keys.image_chunk_write(
                            &identity,
                            &checkpoint.head.image,
                            usize::try_from(ordinal).unwrap_or(usize::MAX),
                            chunk,
                        )?;
                    }
                    Ok(())
                })?;
                if let Some(learned) = learned {
                    self.merge_checkpoint_write(&checkpoint.at(), &checkpoint.head)?;
                    self.merge_learned_write(&checkpoint.at(), learned.as_deref())?;
                }
            }
            self.candidate_merge_copy_cursor_write(&next, CopyState::Checkpoints)
        });
        self.driver.generation_write(source_generation);
        written?;
        Ok(MigrationStep {
            done: false,
            records: page.len(),
        })
    }

    fn candidate_replicas_copy_step(
        &self,
        source_generation: i64,
        candidate_generation: i64,
        cursor: &CandidateMergeCursor,
    ) -> Result<MigrationStep, StorageError> {
        let page = self.candidate_replicas_read(&cursor.identity_key)?;
        let Some(last) = page.last() else {
            return self.candidate_merge_copy_phase_advance(CopyState::Origins);
        };
        let next = CandidateMergeCursor {
            identity_key: last.identity_key.clone(),
            ..CandidateMergeCursor::default()
        };
        self.driver.generation_write(candidate_generation);
        let written = self.atomic(|| {
            for replica in &page {
                self.write_replica_for_identity(&replica.identity_key, replica.replica)?;
            }
            self.candidate_merge_copy_cursor_write(&next, CopyState::Replicas)
        });
        self.driver.generation_write(source_generation);
        written?;
        Ok(MigrationStep {
            done: false,
            records: page.len(),
        })
    }

    fn candidate_merge_copy_cursor_read(&self) -> Result<CandidateMergeCursor, StorageError> {
        self.bootstrap_read(crate::keyspace::bootstrap::CANDIDATE_COPY_CURSOR_KEY)?
            .map(|bytes| {
                CandidateMergeCursor::decode(&bytes).map_err(|error| {
                    StorageError::IncompatibleStore(format!(
                        "candidate merge copy cursor is invalid: {error}"
                    ))
                })
            })
            .transpose()
            .map(Option::unwrap_or_default)
    }

    fn candidate_merge_copy_cursor_write(
        &self,
        cursor: &CandidateMergeCursor,
        phase: CopyState,
    ) -> Result<(), StorageError> {
        let bytes = cursor.encode();
        self.write_bootstrap(
            crate::keyspace::bootstrap::CANDIDATE_COPY_STATE_KEY,
            phase.bytes(),
        )?;
        self.write_bootstrap(
            crate::keyspace::bootstrap::CANDIDATE_COPY_CURSOR_KEY,
            &bytes,
        )
    }

    /// The checkpoints a copy step carries, after `cursor`, from the chunk it stopped at: chunks
    /// until one step's bytes are read, and at least one, so a step costs what one maintenance
    /// step of the engine does however large the images; a checkpoint whose image the step does
    /// not finish is carried on by the next.
    fn candidate_merge_checkpoints_read(
        &self,
        cursor: &CandidateMergeCursor,
    ) -> Result<Vec<CopiedCheckpoint>, StorageError> {
        let identity = self.identity_key.read();
        let budget = self.driver.step_bytes();
        self.driver.keys(&mut |keys| {
            let heads = keys.checkpoints_after(
                &identity,
                (&cursor.table, &cursor.row_id, &cursor.field),
                256,
            )?;
            let mut page = Vec::new();
            let mut bytes = 0usize;
            let mut from = cursor.chunks;
            for ((table, row_id, field), head) in heads {
                if bytes >= budget {
                    break;
                }
                let at = FieldAt::new(&table, &row_id, &field);
                head.check(&at)?;
                let restarted = from > 0 && cursor.effect_id.as_slice() != head.image.as_slice();
                if restarted {
                    from = 0;
                }
                let mut chunks = Vec::new();
                let mut whole = true;
                keys.image_chunks_from(&identity, &head.image, from, &mut |chunk| {
                    if bytes >= budget {
                        whole = false;
                        return Ok(false);
                    }
                    bytes = bytes.saturating_add(chunk.len());
                    chunks.push(chunk.to_vec());
                    Ok(true)
                })?;
                page.push(CopiedCheckpoint {
                    table,
                    row_id,
                    field,
                    head,
                    from,
                    chunks,
                    whole,
                    restarted,
                });
                from = 0;
            }
            Ok(page)
        })
    }

    fn candidate_merge_manifests_read(
        &self,
        cursor: &CandidateMergeCursor,
    ) -> Result<Vec<crate::types::MergeFieldManifest>, StorageError> {
        let identity = self.identity_key.read();
        let budget = self.driver.step_bytes();
        let page = self.driver.keys(&mut |keys| {
            keys.manifests_after(
                &identity,
                Some((&cursor.table, &cursor.row_id, &cursor.field)),
                budget,
            )
        })?;
        for manifest in &page {
            crate::types::MergeFieldManifest::decode(manifest)?;
        }
        Ok(page)
    }

    fn candidate_merge_effects_read(
        &self,
        cursor: &CandidateMergeCursor,
    ) -> Result<Vec<crate::types::MergeEffectRecord>, StorageError> {
        let identity = self.identity_key.read();
        let budget = self.driver.step_bytes();
        let page = self.driver.keys(&mut |keys| {
            keys.effects_after(
                &identity,
                (
                    &cursor.table,
                    &cursor.row_id,
                    &cursor.field,
                    &cursor.effect_id,
                ),
                budget,
            )
        })?;
        for effect in &page {
            crate::types::MergeEffectRecord::decode(effect)?;
        }
        Ok(page)
    }

    fn candidate_replicas_read(
        &self,
        identity_key: &str,
    ) -> Result<Vec<CandidateReplica>, StorageError> {
        let budget = self.driver.step_bytes();
        Ok(self
            .driver
            .keys(&mut |keys| keys.replicas_after(identity_key, budget))?
            .into_iter()
            .map(|(identity_key, replica)| CandidateReplica {
                identity_key,
                replica,
            })
            .collect())
    }

    fn candidate_origin_copy_complete(&self) -> Result<bool, StorageError> {
        Ok(self.candidate_copy_state_read()? == Some(CopyState::Complete))
    }

    fn candidate_origin_copy_cursor_read(&self) -> Result<OriginCursor, StorageError> {
        Ok(self
            .bootstrap_read(crate::keyspace::bootstrap::CANDIDATE_COPY_CURSOR_KEY)?
            .map(|bytes| {
                OriginCursor::decode(&bytes).map_err(|error| {
                    StorageError::IncompatibleStore(format!(
                        "candidate copy cursor is corrupt: {error}"
                    ))
                })
            })
            .transpose()?
            .unwrap_or_default())
    }
}
