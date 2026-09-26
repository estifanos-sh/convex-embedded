use crate::sql;
use std::collections::BTreeSet;

use crate::cell::Value;

use super::{text_value, FieldAt, Txn};
use crate::StorageError;

impl Txn<'_> {
    // A rejected root takes every pending group that causally depends on it out of
    // materialization with it; an accepted descendant of a rejected group cannot exist.
    pub(super) fn merge_reject_descendants(
        &self,
        at: &FieldAt<'_>,
        root_effect_id: &str,
    ) -> Result<(), StorageError> {
        let manifest = self
            .merge_manifest_read(at)?
            .ok_or_else(|| StorageError::Unsatisfiable("rejected merge field is missing".into()))?;
        let scope = self.merge_lineage_scope(at)?.ok_or_else(|| {
            StorageError::Unsatisfiable("rejected merge lineage is missing".into())
        })?;
        if scope.epoch != u64::try_from(manifest.epoch).unwrap_or(u64::MAX) {
            return Err(StorageError::Unsatisfiable(
                "rejected merge scope does not match its manifest".into(),
            ));
        }
        let (field_state, _) = self.merge_repository_hydrate_filtered(&manifest, true, true)?;
        let root = self.merge_effect_read(at, root_effect_id)?.ok_or_else(|| {
            StorageError::Unsatisfiable("rejected merge effect is missing".into())
        })?;
        let root_group =
            merge::decode_group_id(&root.payload).map_err(StorageError::Unsatisfiable)?;
        let descendants = field_state.with_materialized_engine(manifest.kind, |engine| {
            Ok(engine
                .group(&root_group)
                .descendants()
                .into_iter()
                .collect::<BTreeSet<_>>())
        })?;
        if !descendants.contains(&root_group) {
            return Err(StorageError::Unsatisfiable(
                "rejected merge group is not materialized".into(),
            ));
        }
        for effect in self.merge_effects_for_manifest(&manifest)? {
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
                sql::merge_state::REJECT_EFFECT,
                vec![
                    text_value(self.identity_key),
                    text_value(at.table),
                    text_value(at.row_id),
                    text_value(at.field),
                    Value::from_i64(manifest.epoch),
                    text_value(effect.effect_id),
                ],
            )?;
        }
        Ok(())
    }
}
