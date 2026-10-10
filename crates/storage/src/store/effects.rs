use super::{FieldAt, StorageError, Txn};
use crate::keyspace::merge::Place;

impl Txn<'_> {
    pub(super) fn merge_effect_append(
        &self,
        effect: &crate::types::MergeEffectRecord,
    ) -> Result<(), StorageError> {
        crate::types::MergeEffectRecord::decode(effect)?;
        let manifest = self.merge_manifest_read(&effect.at())?.ok_or_else(|| {
            StorageError::Unsatisfiable("merge effect has no field manifest".to_owned())
        })?;
        if manifest.kind != effect.kind {
            return Err(StorageError::Unsatisfiable(
                "merge effect kind does not match its manifest".to_owned(),
            ));
        }
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.effect_insert(&identity, effect))
    }

    pub(super) fn merge_effect_copy(
        &self,
        effect: &crate::types::MergeEffectRecord,
    ) -> Result<(), StorageError> {
        if let Some(existing) = self.merge_effect_row_read(&effect.at(), &effect.effect_id)? {
            if existing == *effect {
                return Ok(());
            }
            return Err(StorageError::Unsatisfiable(
                "merge effect id was reused with different causal bytes".to_owned(),
            ));
        }
        self.merge_effect_append(effect)
    }

    pub(super) fn merge_effect_row_read(
        &self,
        at: &FieldAt<'_>,
        effect_id: &crate::types::EffectId,
    ) -> Result<Option<crate::types::MergeEffectRecord>, StorageError> {
        let identity = self.identity_key.read();
        let effect = self
            .driver
            .keys(&mut |keys| keys.effect_read(Place::new(&identity, at), effect_id))?;
        if let Some(effect) = &effect {
            crate::types::MergeEffectRecord::decode(effect)?;
        }
        Ok(effect)
    }

    /// Mark this replica's own pending effect as applied by the deployment. Its cursor arrives
    /// with the pull that shows it in the field's log, which is when it becomes `applied`.
    pub(super) fn merge_effect_accept(
        &self,
        at: &FieldAt<'_>,
        effect_id: &crate::types::EffectId,
        hash: &crate::types::Digest,
    ) -> Result<(), StorageError> {
        let existing = self.merge_effect_row_read(at, effect_id)?.ok_or_else(|| {
            StorageError::Unsatisfiable("accepted merge effect is not held locally".to_owned())
        })?;
        if existing.hash != *hash {
            return Err(StorageError::Unsatisfiable(
                "accepted merge effect does not match the effect held locally".to_owned(),
            ));
        }
        match existing.status {
            crate::types::MergeEffectStatus::Pending => self
                .merge_effect_status_write(
                    at,
                    effect_id,
                    crate::types::MergeEffectStatus::Accepted,
                    None,
                )
                .map(|_| ()),
            crate::types::MergeEffectStatus::Accepted
            | crate::types::MergeEffectStatus::Applied => Ok(()),
            crate::types::MergeEffectStatus::Rejected => Err(StorageError::Unsatisfiable(
                "accepted merge effect was already rejected locally".to_owned(),
            )),
        }
    }

    /// Record one pulled effect as applied; whether this replica had already applied it.
    pub(super) fn merge_remote_effect_write(
        &self,
        change: &crate::types::RemoteMergeChange,
        row_id: &str,
        incoming: &crate::types::RemoteMergeEffect,
        now_ms: i64,
    ) -> Result<bool, StorageError> {
        let (table, field, kind) = (&change.table, &change.field, change.kind);
        let at = FieldAt::new(table, row_id, field);
        let existing = self.merge_effect_row_read(&at, &incoming.effect_id)?;
        let applied = existing
            .as_ref()
            .is_some_and(|existing| existing.status == crate::types::MergeEffectStatus::Applied);
        match existing {
            // Only an effect this replica does not hold yet is copied into a record of its own.
            None => self.merge_effect_append(&crate::types::MergeEffectRecord {
                effect_id: incoming.effect_id,
                table: table.to_owned(),
                row_id: row_id.to_owned(),
                field: field.to_owned(),
                kind,
                payload: incoming.payload.clone(),
                hash: incoming.hash,
                intent: None,
                status: crate::types::MergeEffectStatus::Applied,
                append_cursor: Some(incoming.cursor.clone()),
                created_time: now_ms,
            })?,
            Some(existing)
                if existing.kind != kind
                    || existing.hash != incoming.hash
                    || existing.payload != incoming.payload =>
            {
                return Err(StorageError::Unsatisfiable(
                    "remote merge effect ID was reused with different causal bytes".to_owned(),
                ));
            }
            Some(existing) if existing.status == crate::types::MergeEffectStatus::Applied => {
                if existing.append_cursor.as_deref() != Some(incoming.cursor.as_str()) {
                    return Err(StorageError::Unsatisfiable(
                        "remote merge effect ID was reused with a different append cursor"
                            .to_owned(),
                    ));
                }
            }
            Some(existing)
                if matches!(
                    existing.status,
                    crate::types::MergeEffectStatus::Pending
                        | crate::types::MergeEffectStatus::Accepted
                ) =>
            {
                self.merge_effect_status_write(
                    &FieldAt::new(table, row_id, field),
                    &existing.effect_id,
                    crate::types::MergeEffectStatus::Applied,
                    Some(&incoming.cursor),
                )?;
            }
            Some(_) => {
                return Err(StorageError::Unsatisfiable(
                    "remote merge effect was already rejected locally".to_owned(),
                ));
            }
        }
        Ok(applied)
    }

    /// Moves a pending or accepted effect to `status`; answers whether it moved.
    #[inline(never)]
    pub(super) fn merge_effect_status_write(
        &self,
        at: &FieldAt<'_>,
        effect_id: &crate::types::EffectId,
        status: crate::types::MergeEffectStatus,
        cursor: Option<&str>,
    ) -> Result<bool, StorageError> {
        use crate::types::MergeEffectStatus::{Accepted, Pending, Rejected};
        let from: &[crate::types::MergeEffectStatus] = if matches!(status, Accepted | Rejected) {
            &[Pending]
        } else {
            &[Pending, Accepted]
        };
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            keys.effect_settle(Place::new(&identity, at), effect_id, from, status, cursor)
        })
    }
}
