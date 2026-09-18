use super::{
    blob_at, int_at, json_decode, json_map_str, lock, optional_text_at, sql, text_at, text_value,
    validate_crdt_effect, EmbeddedStore, StorageError, Value, READ_CAP,
};

impl EmbeddedStore {
    pub(super) fn crdt_effect_payload_read_unlocked(
        &self,
        effect: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<Vec<u8>, StorageError> {
        if effect.contains_key("payload") {
            return Err(StorageError::Unsatisfiable(
                "queued push CRDT effect retained causal bytes".to_owned(),
            ));
        }
        let table = json_map_str(effect, "table", "table")?;
        let row_id = json_map_str(effect, "rowId", "rowId")?;
        let field = json_map_str(effect, "field", "field")?;
        let effect_id = json_map_str(effect, "effectId", "effectId")?;
        let hash = json_map_str(effect, "hash", "hash")?;
        let actor_id = json_map_str(effect, "actorId", "actorId")?;
        let kind = crate::types::CrdtFieldKind::parse_wire(json_map_str(effect, "kind", "kind")?)
            .ok_or_else(|| json_decode("kind"))?;
        let intent = effect.get("intent").ok_or_else(|| json_decode("intent"))?;
        let record = self
            .crdt_effect_read_unlocked(table, row_id, field, effect_id)?
            .ok_or_else(|| {
                StorageError::Unsatisfiable(format!(
                    "queued CRDT effect id is absent from the effect repository: {table}.{field}:{row_id}"
                ))
            })?;
        if record.table != table
            || record.row_id != row_id
            || record.field != field
            || record.kind != kind
            || record.hash != hash
            || record.actor_id.as_deref() != Some(actor_id)
            || record.intent.as_ref() != Some(intent)
        {
            return Err(StorageError::Unsatisfiable(format!(
                "queued CRDT effect reference does not match its causal entry: {table}.{field}:{row_id}"
            )));
        }
        Ok(record.payload)
    }

    pub fn crdt_effect_append(
        &self,
        effect: &crate::types::CrdtEffectRecord,
    ) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| self.crdt_effect_append_unlocked(effect))?;
        lock(&self.hydrated_field_cache).remove_field(&effect.table, &effect.row_id, &effect.field);
        Ok(())
    }

    pub(super) fn crdt_effect_append_unlocked(
        &self,
        effect: &crate::types::CrdtEffectRecord,
    ) -> Result<(), StorageError> {
        validate_crdt_effect(effect)?;
        let manifest = self
            .crdt_manifest_read_unlocked(&effect.table, &effect.row_id, &effect.field)?
            .ok_or_else(|| {
                StorageError::Unsatisfiable("CRDT effect has no field manifest".to_owned())
            })?;
        if manifest.kind != effect.kind || manifest.epoch != effect.epoch {
            return Err(StorageError::Unsatisfiable(
                "CRDT effect kind or epoch does not match its manifest".to_owned(),
            ));
        }
        let intent = effect
            .intent
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        self.driver.execute(
            sql::crdt_state::write_crdt_effect(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(effect.table.clone()),
                text_value(effect.row_id.clone()),
                text_value(effect.field.clone()),
                Value::from_i64(effect.epoch),
                text_value(effect.effect_id.clone()),
                effect
                    .actor_id
                    .as_ref()
                    .map_or(Value::Null, |actor_id| text_value(actor_id.clone())),
                text_value(effect.kind.as_wire().to_owned()),
                text_value(effect.hash.clone()),
                intent.map_or(Value::Null, text_value),
                text_value(effect.status.as_wire().to_owned()),
                effect
                    .append_cursor
                    .as_ref()
                    .map_or(Value::Null, |cursor| text_value(cursor.clone())),
                Value::Blob(effect.payload.clone()),
                Value::from_i64(effect.created_time),
            ],
        )
    }

    pub(super) fn crdt_effect_copy_unlocked(
        &self,
        effect: &crate::types::CrdtEffectRecord,
    ) -> Result<(), StorageError> {
        if let Some(existing) = self.crdt_effect_row_read_unlocked(
            &effect.table,
            &effect.row_id,
            &effect.field,
            effect.epoch,
            &effect.effect_id,
        )? {
            if existing == *effect {
                return Ok(());
            }
            return Err(StorageError::Unsatisfiable(
                "CRDT effect id was reused with different causal bytes".to_owned(),
            ));
        }
        self.crdt_effect_append_unlocked(effect)
    }

    pub(super) fn crdt_effect_read_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        effect_id: &str,
    ) -> Result<Option<crate::types::CrdtEffectRecord>, StorageError> {
        let manifest = self
            .crdt_manifest_read_unlocked(table, row_id, field)?
            .ok_or_else(|| {
                StorageError::Unsatisfiable("CRDT effect read has no field manifest".to_owned())
            })?;
        let effect =
            self.crdt_effect_row_read_unlocked(table, row_id, field, manifest.epoch, effect_id)?;
        if effect
            .as_ref()
            .is_some_and(|effect| effect.kind != manifest.kind)
        {
            return Err(StorageError::Unsatisfiable(
                "CRDT effect repository kind does not match its manifest".to_owned(),
            ));
        }
        Ok(effect)
    }

    pub(super) fn crdt_effect_row_read_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        epoch: i64,
        effect_id: &str,
    ) -> Result<Option<crate::types::CrdtEffectRecord>, StorageError> {
        self.driver.run_row(
            sql::crdt_state::read_crdt_effect_by_id(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(table.to_owned()),
                text_value(row_id.to_owned()),
                text_value(field.to_owned()),
                Value::from_i64(epoch),
                text_value(effect_id.to_owned()),
            ],
            |row| {
                let kind = crate::types::CrdtFieldKind::parse_wire(&text_at(row, 2)?)
                    .ok_or_else(|| json_decode("CRDT effect kind"))?;
                let status = crate::types::CrdtEffectStatus::parse_wire(&text_at(row, 5)?)
                    .ok_or_else(|| json_decode("CRDT effect status"))?;
                let effect = crate::types::CrdtEffectRecord {
                    effect_id: text_at(row, 0)?,
                    actor_id: optional_text_at(row, 1)?,
                    table: table.to_owned(),
                    row_id: row_id.to_owned(),
                    field: field.to_owned(),
                    kind,
                    epoch,
                    hash: text_at(row, 3)?,
                    intent: optional_text_at(row, 4)?
                        .map(|intent| {
                            serde_json::from_str(&intent).map_err(|error| StorageError::Decode {
                                expected: "CRDT effect intent JSON",
                                index: 4,
                                got: error.to_string(),
                            })
                        })
                        .transpose()?,
                    status,
                    append_cursor: optional_text_at(row, 6)?,
                    payload: blob_at(row, 7)?,
                    created_time: int_at(row, 8)?,
                };
                validate_crdt_effect(&effect)?;
                Ok(effect)
            },
        )
    }

    pub fn crdt_effect_read(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        effect_id: &str,
    ) -> Result<Option<crate::types::CrdtEffectRecord>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.crdt_effect_read_unlocked(table, row_id, field, effect_id)
    }

    pub fn crdt_effect_page_read(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        limit: usize,
    ) -> Result<Vec<crate::types::CrdtEffectRecord>, StorageError> {
        Ok(self
            .crdt_effect_page_read_after(table, row_id, field, 0, None, limit)?
            .entries)
    }

    pub fn crdt_effect_page_read_after(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        epoch: i64,
        after: Option<&crate::types::CrdtEffectCursor>,
        limit: usize,
    ) -> Result<crate::types::CrdtEffectPage, StorageError> {
        if limit == 0 || limit > READ_CAP {
            return Err(StorageError::Unsatisfiable(format!(
                "CRDT effect page size {limit} outside 1..={READ_CAP}"
            )));
        }
        if epoch < 0 {
            return Err(StorageError::Unsatisfiable(
                "CRDT effect epoch cannot be negative".to_owned(),
            ));
        }
        let _guard = lock(&self.operation_lock);
        let manifest = self
            .crdt_manifest_read_unlocked(table, row_id, field)?
            .ok_or_else(|| {
                StorageError::Unsatisfiable("CRDT effect page has no manifest".to_owned())
            })?;
        if manifest.epoch != epoch {
            return Err(StorageError::Unsatisfiable(
                "CRDT effect page epoch does not match its manifest".to_owned(),
            ));
        }
        let mut effects = Vec::with_capacity(limit.saturating_add(1));
        self.driver.run_rows(
            sql::crdt_state::read_crdt_effects(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(table.to_owned()),
                text_value(row_id.to_owned()),
                text_value(field.to_owned()),
                Value::from_i64(epoch),
                Value::from_i64(after.map_or(0, |cursor| cursor.created_time)),
                Value::from_i64(after.map_or(0, |cursor| cursor.created_time)),
                text_value(after.map_or_else(String::new, |cursor| cursor.effect_id.clone())),
                Value::from_i64(i64::try_from(limit.saturating_add(1)).unwrap_or(i64::MAX)),
            ],
            |row| {
                let kind = crate::types::CrdtFieldKind::parse_wire(&text_at(row, 2)?)
                    .ok_or_else(|| json_decode("CRDT effect kind"))?;
                let status = crate::types::CrdtEffectStatus::parse_wire(&text_at(row, 5)?)
                    .ok_or_else(|| json_decode("CRDT effect status"))?;
                let intent = optional_text_at(row, 4)?
                    .map(|intent| {
                        serde_json::from_str(&intent).map_err(|error| StorageError::Decode {
                            expected: "CRDT effect intent JSON",
                            index: 4,
                            got: error.to_string(),
                        })
                    })
                    .transpose()?;
                let effect = crate::types::CrdtEffectRecord {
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
                validate_crdt_effect(&effect)?;
                if effect.kind != manifest.kind {
                    return Err(StorageError::Unsatisfiable(
                        "CRDT effect repository kind does not match its manifest".to_owned(),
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
        let cursor = (!is_done).then(|| crate::types::CrdtEffectCursor {
            created_time: effects.last().map_or(0, |effect| effect.created_time),
            effect_id: effects
                .last()
                .map_or_else(String::new, |effect| effect.effect_id.clone()),
            cursor: effects
                .last()
                .and_then(|effect| effect.append_cursor.clone())
                .unwrap_or_default(),
        });
        Ok(crate::types::CrdtEffectPage {
            entries: effects,
            cursor,
            is_done,
        })
    }

    /// Mark this replica's own pending effect as applied by the deployment. Its cursor arrives
    /// with the pull that shows it in the field's log, which is when it becomes `applied`.
    pub(super) fn crdt_effect_accept_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        epoch: i64,
        effect_id: &str,
        hash: &str,
    ) -> Result<(), StorageError> {
        let existing = self
            .crdt_effect_read_unlocked(table, row_id, field, effect_id)?
            .ok_or_else(|| {
                StorageError::Unsatisfiable("accepted CRDT effect is not held locally".to_owned())
            })?;
        if existing.epoch != epoch || existing.hash != hash {
            return Err(StorageError::Unsatisfiable(
                "accepted CRDT effect does not match the effect held locally".to_owned(),
            ));
        }
        match existing.status {
            crate::types::CrdtEffectStatus::Pending => self.driver.execute(
                sql::crdt_state::accept_crdt_effect(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(table.to_owned()),
                    text_value(row_id.to_owned()),
                    text_value(field.to_owned()),
                    Value::from_i64(epoch),
                    text_value(effect_id.to_owned()),
                ],
            ),
            crate::types::CrdtEffectStatus::Accepted | crate::types::CrdtEffectStatus::Applied => {
                Ok(())
            }
            crate::types::CrdtEffectStatus::Rejected => Err(StorageError::Unsatisfiable(
                "accepted CRDT effect was already rejected locally".to_owned(),
            )),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn crdt_remote_effect_write_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        kind: crate::types::CrdtFieldKind,
        epoch: i64,
        incoming: &crate::types::RemoteCrdtEffect,
        now_ms: i64,
    ) -> Result<(), StorageError> {
        let record = crate::types::CrdtEffectRecord {
            effect_id: incoming.effect_id.clone(),
            actor_id: None,
            table: table.to_owned(),
            row_id: row_id.to_owned(),
            field: field.to_owned(),
            kind,
            epoch,
            payload: incoming.payload.clone(),
            hash: incoming.hash.clone(),
            intent: None,
            status: crate::types::CrdtEffectStatus::Applied,
            append_cursor: Some(incoming.cursor.clone()),
            created_time: now_ms,
        };
        validate_crdt_effect(&record)?;
        let existing = self.crdt_effect_read_unlocked(table, row_id, field, &incoming.effect_id)?;
        match existing {
            None => self.crdt_effect_append_unlocked(&record),
            Some(existing)
                if existing.kind != kind
                    || existing.epoch != epoch
                    || existing.hash != incoming.hash
                    || existing.payload != incoming.payload =>
            {
                Err(StorageError::Unsatisfiable(
                    "remote CRDT effect ID was reused with different causal bytes".to_owned(),
                ))
            }
            Some(existing) if existing.status == crate::types::CrdtEffectStatus::Applied => {
                if existing.append_cursor.as_deref() != Some(incoming.cursor.as_str()) {
                    return Err(StorageError::Unsatisfiable(
                        "remote CRDT effect ID was reused with a different append cursor"
                            .to_owned(),
                    ));
                }
                Ok(())
            }
            Some(existing)
                if matches!(
                    existing.status,
                    crate::types::CrdtEffectStatus::Pending
                        | crate::types::CrdtEffectStatus::Accepted
                ) =>
            {
                self.driver.execute(
                    sql::crdt_state::settle_crdt_effect(),
                    vec![
                        text_value(crate::types::CrdtEffectStatus::Applied.as_wire().to_owned()),
                        text_value(incoming.cursor.clone()),
                        text_value(self.identity_key.clone()),
                        text_value(table.to_owned()),
                        text_value(row_id.to_owned()),
                        text_value(field.to_owned()),
                        Value::from_i64(epoch),
                        text_value(existing.effect_id),
                    ],
                )
            }
            Some(_) => Err(StorageError::Unsatisfiable(
                "remote CRDT effect was already rejected locally".to_owned(),
            )),
        }
    }
}
