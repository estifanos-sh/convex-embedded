use super::repository::merge_manifest_from_row;
use super::{
    text_value, FieldAt, FxHashSet, StorageError, Txn, Value, READ_CAP,
    REMOTE_PUSH_ENVELOPE_PREFIX, REMOTE_PUSH_ENVELOPE_PREFIX_END,
};
use crate::sql;
use crate::types::{
    CutCheckpoint, CutGroup, FieldCut, FieldInventory, GroupCounts, InventoryCursor, InventoryPage,
    MergeEffectStatus, MergeFieldManifest,
};

/// The most fields one inventory page reports: each is hydrated to count what it renders inert.
pub(crate) const INVENTORY_PAGE_MAX: usize = 64;

/// The deployment's replay window (`REPLAY_TTL_MS` in `component/ledger.ts`): a push retried
/// after it is a new request rather than a replay of the old one.
pub(crate) const DRAFT_REPLAY_WINDOW_MS: i64 = 60_000;

impl Txn<'_> {
    pub(super) fn recovery_inventory_read(
        &self,
        after: Option<&InventoryCursor>,
        limit: usize,
    ) -> Result<InventoryPage, StorageError> {
        if limit == 0 || limit > INVENTORY_PAGE_MAX {
            return Err(StorageError::Unsatisfiable(format!(
                "recovery inventory page size {limit} outside 1..={INVENTORY_PAGE_MAX}"
            )));
        }
        let (table, row_id, field) = after.map_or(("", "", ""), |cursor| {
            (
                cursor.table.as_str(),
                cursor.row_id.as_str(),
                cursor.field.as_str(),
            )
        });
        let mut manifests = Vec::with_capacity(limit + 1);
        self.driver.run_rows(
            sql::merge_state::READ_MANIFESTS_AFTER,
            vec![
                text_value(self.identity_key),
                text_value(table),
                text_value(table),
                text_value(row_id),
                text_value(row_id),
                text_value(field),
                Value::from_i64(i64::try_from(limit + 1).unwrap_or(i64::MAX)),
            ],
            |row| {
                let (table, row_id, field) = (row.text(0)?, row.text(1)?, row.text(2)?);
                manifests.push(merge_manifest_from_row(
                    &FieldAt::new(&table, &row_id, &field),
                    3,
                    row,
                )?);
                Ok(())
            },
        )?;
        let is_done = manifests.len() <= limit;
        manifests.truncate(limit);
        let expired = self.recovery_expired_effects()?;
        let entries = manifests
            .iter()
            .map(|manifest| {
                let groups = self.recovery_group_counts(manifest)?;
                let stranded =
                    self.recovery_count(sql::merge_state::COUNT_STRANDED, manifest, None)?;
                let expired_here = expired
                    .iter()
                    .filter(|(table, row_id, field, _)| {
                        (table.as_str(), row_id.as_str(), field.as_str())
                            == (
                                manifest.table.as_str(),
                                manifest.row_id.as_str(),
                                manifest.field.as_str(),
                            )
                    })
                    .map(|(_, _, _, effect_id)| effect_id.as_str())
                    .collect::<FxHashSet<_>>();
                let expired_count = if expired_here.is_empty() {
                    0
                } else {
                    self.recovery_expired_count(manifest, &expired_here)?
                };
                let inert = if manifest.held {
                    self.merge_field_current_read(manifest, |field| {
                        Ok(u64::try_from(field.inert(manifest.kind)?.len()).unwrap_or(u64::MAX))
                    })?
                } else {
                    0
                };
                Ok(FieldInventory::new(
                    manifest,
                    groups,
                    stranded,
                    expired_count,
                    inert,
                ))
            })
            .collect::<Result<Vec<_>, StorageError>>()?;
        let cursor = (!is_done)
            .then(|| entries.last())
            .flatten()
            .map(|last| InventoryCursor {
                table: last.table.clone(),
                row_id: last.row_id.clone(),
                field: last.field.clone(),
            });
        Ok(InventoryPage {
            entries,
            cursor,
            is_done,
        })
    }

    fn recovery_count(
        &self,
        statement: &str,
        manifest: &MergeFieldManifest,
        status: Option<MergeEffectStatus>,
    ) -> Result<u64, StorageError> {
        let mut params = vec![
            text_value(self.identity_key),
            text_value(&manifest.table),
            text_value(&manifest.row_id),
            text_value(&manifest.field),
            Value::from_i64(manifest.epoch),
        ];
        params.extend(status.map(|status| text_value(status.as_wire())));
        let mut count = 0;
        self.driver.run_rows(statement, params, |row| {
            count = u64::try_from(row.int(0)?).unwrap_or(0);
            Ok(())
        })?;
        Ok(count)
    }

    fn recovery_group_counts(
        &self,
        manifest: &MergeFieldManifest,
    ) -> Result<GroupCounts, StorageError> {
        let count =
            |status| self.recovery_count(sql::merge_state::COUNT_EFFECTS, manifest, Some(status));
        Ok(GroupCounts {
            pending: count(MergeEffectStatus::Pending)?,
            accepted: count(MergeEffectStatus::Accepted)?,
            applied: count(MergeEffectStatus::Applied)?,
            rejected: count(MergeEffectStatus::Rejected)?,
        })
    }

    /// The merge groups every push queued longer than the replay window names, as
    /// (table, row, field, effect).
    fn recovery_expired_effects(
        &self,
    ) -> Result<Vec<(String, String, String, String)>, StorageError> {
        let horizon = crate::clock::wall_ms()
            .map(crate::clock::millis)?
            .saturating_sub(DRAFT_REPLAY_WINDOW_MS);
        let mut envelopes = Vec::new();
        self.driver.run_rows(
            sql::replication::READ_REMOTE_PUSH_ENVELOPE_TIMES,
            vec![
                text_value(self.identity_key),
                text_value(REMOTE_PUSH_ENVELOPE_PREFIX),
                text_value(REMOTE_PUSH_ENVELOPE_PREFIX_END),
            ],
            |row| {
                if row.int(1)? < horizon {
                    envelopes.push(row.text(0)?);
                }
                Ok(())
            },
        )?;
        let mut effects = Vec::new();
        for envelope in envelopes {
            let envelope: serde_json::Value =
                serde_json::from_str(&self.hydrate_push_envelope(&envelope)?).map_err(|error| {
                    StorageError::Unsatisfiable(format!("queued push envelope is corrupt: {error}"))
                })?;
            for reference in envelope
                .get("merge")
                .and_then(serde_json::Value::as_array)
                .into_iter()
                .flatten()
            {
                let text = |key: &str| {
                    reference
                        .get(key)
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_owned)
                        .ok_or_else(|| {
                            StorageError::Unsatisfiable(format!(
                                "queued push merge reference has no {key}"
                            ))
                        })
                };
                effects.push((
                    text("table")?,
                    text("rowId")?,
                    text("field")?,
                    text("effectId")?,
                ));
            }
        }
        Ok(effects)
    }

    /// How many of `effects` are still pending at the manifest's epoch.
    fn recovery_expired_count(
        &self,
        manifest: &MergeFieldManifest,
        effects: &FxHashSet<&str>,
    ) -> Result<u64, StorageError> {
        let mut count = 0;
        self.driver.run_rows(
            sql::merge_state::READ_PENDING_IDS,
            vec![
                text_value(self.identity_key),
                text_value(&manifest.table),
                text_value(&manifest.row_id),
                text_value(&manifest.field),
                Value::from_i64(manifest.epoch),
            ],
            |row| {
                if effects.contains(row.text(0)?.as_str()) {
                    count += 1;
                }
                Ok(())
            },
        )?;
        Ok(count)
    }

    /// One held field's history as it stands in this read: the stored checkpoint, every group
    /// after it, and the state they fold to.
    pub(super) fn recovery_cut_read(&self, at: &FieldAt<'_>) -> Result<FieldCut, StorageError> {
        FieldAt::decode(at)?;
        let manifest = self
            .merge_manifest_read(at)?
            .ok_or_else(|| StorageError::Unsatisfiable("field cut has no manifest".to_owned()))?;
        if !manifest.held {
            return Err(StorageError::Unsatisfiable(
                "field cut refused: the field's history is not held".to_owned(),
            ));
        }
        let checkpoint = match &manifest.checkpoint {
            None => None,
            Some(reference) => {
                let stored = self
                    .merge_checkpoint_read(at, manifest.epoch)?
                    .ok_or_else(|| {
                        StorageError::Unsatisfiable("field cut checkpoint is missing".to_owned())
                    })?;
                Some(CutCheckpoint {
                    hash: stored.hash,
                    through_cursor: reference.through_cursor.clone(),
                    bytes: stored.bytes,
                })
            }
        };
        let (mut tail, mut drafts) = (Vec::new(), Vec::new());
        let mut after = None;
        loop {
            let page = self.merge_effect_page_read(at, manifest.epoch, after.as_ref(), READ_CAP)?;
            for effect in page.entries {
                let group = CutGroup {
                    epoch: manifest.epoch,
                    effect_id: effect.effect_id,
                    status: effect.status.as_wire().to_owned(),
                    append_cursor: effect.append_cursor,
                    hash: effect.hash,
                    payload: effect.payload,
                };
                match effect.status {
                    MergeEffectStatus::Applied | MergeEffectStatus::Accepted => tail.push(group),
                    MergeEffectStatus::Pending | MergeEffectStatus::Rejected => drafts.push(group),
                }
            }
            if page.is_done {
                break;
            }
            after = page.cursor;
        }
        let mut stranded = Vec::new();
        self.driver.run_rows(
            sql::merge_state::READ_STRANDED,
            vec![
                text_value(self.identity_key),
                text_value(at.table),
                text_value(at.row_id),
                text_value(at.field),
                Value::from_i64(manifest.epoch),
                Value::from_i64(i64::try_from(READ_CAP).unwrap_or(i64::MAX)),
            ],
            |row| {
                stranded.push(CutGroup {
                    epoch: row.int(0)?,
                    effect_id: row.text(1)?,
                    status: row.text(2)?,
                    append_cursor: row.optional_text(3)?,
                    hash: row.text(4)?,
                    payload: row.blob(5)?.to_vec(),
                });
                Ok(())
            },
        )?;
        let state = FieldCut::fold(manifest.kind, checkpoint.as_ref(), &tail)?;
        FieldCut {
            table: manifest.table,
            row_id: manifest.row_id,
            field: manifest.field,
            kind: manifest.kind,
            epoch: manifest.epoch,
            version: manifest.version,
            accepted_cursor: manifest.accepted_cursor,
            clock: manifest.accepted_frontier,
            checkpoint,
            tail,
            drafts,
            stranded,
            state,
            digest: String::new(),
        }
        .seal()
    }
}
