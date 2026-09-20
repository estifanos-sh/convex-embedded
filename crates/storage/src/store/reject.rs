use std::collections::BTreeSet;

use turso_core::Value;

use super::{text_value, EmbeddedStore};
use crate::StorageError;

impl EmbeddedStore {
    // A rejected root takes every pending group that causally depends on it out of
    // materialization with it; an accepted descendant of a rejected group cannot exist.
    pub(super) fn merge_reject_descendants_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        root_effect_id: &str,
    ) -> Result<(), StorageError> {
        let manifest = self
            .merge_manifest_read_unlocked(table, row_id, field)?
            .ok_or_else(|| StorageError::Unsatisfiable("rejected merge field is missing".into()))?;
        let scope = self
            .merge_lineage_scope_unlocked(table, row_id, field)?
            .ok_or_else(|| {
                StorageError::Unsatisfiable("rejected merge lineage is missing".into())
            })?;
        if scope.epoch != u64::try_from(manifest.epoch).unwrap_or(u64::MAX) {
            return Err(StorageError::Unsatisfiable(
                "rejected merge scope does not match its manifest".into(),
            ));
        }
        let (field_state, _) =
            self.merge_repository_hydrate_filtered_unlocked(&manifest, true, true)?;
        let root = self
            .merge_effect_read_unlocked(table, row_id, field, root_effect_id)?
            .ok_or_else(|| {
                StorageError::Unsatisfiable("rejected merge effect is missing".into())
            })?;
        let root_group =
            merge::decode_group_id(&root.payload).map_err(StorageError::Unsatisfiable)?;
        let descendants = field_state.with_materialized_engine(manifest.kind, |engine| {
            Ok(engine
                .ordinary_group_descendants_including(&root_group)
                .into_iter()
                .collect::<BTreeSet<_>>())
        })?;
        if !descendants.contains(&root_group) {
            return Err(StorageError::Unsatisfiable(
                "rejected merge group is not materialized".into(),
            ));
        }
        for effect in self.merge_effects_for_manifest_unlocked(&manifest)? {
            if effect.status != crate::types::MergeEffectStatus::Pending {
                continue;
            }
            let Ok(group) = merge::decode_group_id(&effect.payload) else {
                continue;
            };
            if !descendants.contains(&group) {
                continue;
            }
            self.driver.execute(
                crate::sql::merge_state::reject_merge_effect(),
                vec![
                    text_value(&self.identity_key),
                    text_value(table),
                    text_value(row_id),
                    text_value(field),
                    Value::from_i64(manifest.epoch),
                    text_value(effect.effect_id),
                ],
            )?;
        }
        Ok(())
    }
}
