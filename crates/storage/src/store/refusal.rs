use std::collections::{BTreeMap, BTreeSet};

use turso_core::Value;

use super::{blob_at, int_at, lock, optional_text_at, text_at, text_value, EmbeddedStore};
use crate::field::{
    self, MergeGroupRejectionCode, MergeRecoveryCause, MergeRefusal, MergeRefusalPage, MergeRejection,
    MergeToken, REFUSAL_CAUSE_MESSAGE_MAX_SCALARS, REFUSAL_PAGE_MAX_ITEMS,
};
use crate::{StorageError, READ_CAP};

const REFUSAL_CURSOR_DOMAIN: &[u8] = b"convex-embedded/merge/refusal-cursor\0";
const REFUSAL_CURSOR_MAX_BYTES: usize = 256;

#[derive(Clone)]
struct StoredMergeRefusal {
    token: MergeToken,
    effect_id: String,
    code: MergeGroupRejectionCode,
    cause: MergeRecoveryCause,
}

impl EmbeddedStore {
    pub(super) fn merge_refusal_retain_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        root_effect_id: &str,
        rejection: &MergeRejection,
    ) -> Result<(), StorageError> {
        let manifest = self
            .merge_manifest_read_unlocked(table, row_id, field)?
            .ok_or_else(|| StorageError::Unsatisfiable("refused merge field is missing".into()))?;
        let scope = self
            .merge_lineage_scope_unlocked(table, row_id, field)?
            .ok_or_else(|| StorageError::Unsatisfiable("refused merge lineage is missing".into()))?;
        if scope.epoch != u64::try_from(manifest.epoch).unwrap_or(u64::MAX) {
            return Err(StorageError::Unsatisfiable(
                "refused merge scope does not match its manifest".into(),
            ));
        }
        let (field_state, _) = self.merge_repository_hydrate_refusal_unlocked(&manifest)?;
        let root = self
            .merge_effect_read_unlocked(table, row_id, field, root_effect_id)?
            .ok_or_else(|| StorageError::Unsatisfiable("refused merge effect is missing".into()))?;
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
                "refused merge group is not materialized".into(),
            ));
        }
        let cause = bounded_cause(&rejection.cause);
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
            let token = field::group_token(scope, &group)?;
            let code = if group == root_group {
                rejection.code
            } else {
                MergeGroupRejectionCode::DependencyRejected
            };
            self.driver.execute(
                crate::sql::merge_state::write_merge_refusal(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(table.to_owned()),
                    text_value(row_id.to_owned()),
                    text_value(field.to_owned()),
                    Value::from_i64(manifest.epoch),
                    Value::Blob(token.bytes),
                    text_value(effect.effect_id.clone()),
                    text_value(code.as_wire().to_owned()),
                    cause
                        .code
                        .as_ref()
                        .map_or(Value::Null, |value| text_value(value.clone())),
                    text_value(cause.message.clone()),
                ],
            )?;
            self.driver.execute(
                crate::sql::merge_state::reject_merge_effect(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(table.to_owned()),
                    text_value(row_id.to_owned()),
                    text_value(field.to_owned()),
                    Value::from_i64(manifest.epoch),
                    text_value(effect.effect_id),
                ],
            )?;
        }
        Ok(())
    }

    pub fn merge_refusal_count(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
    ) -> Result<usize, StorageError> {
        let _guard = lock(&self.operation_lock);
        let Some((_, epoch, _)) = self.merge_refusal_scope_unlocked(table, row_id, field)? else {
            return Ok(0);
        };
        self.driver
            .run_row(
                crate::sql::merge_state::count_merge_refusals(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(table.to_owned()),
                    text_value(row_id.to_owned()),
                    text_value(field.to_owned()),
                    Value::from_i64(epoch),
                ],
                |row| int_at(row, 0),
            )?
            .map_or(Ok(0), |count| {
                usize::try_from(count).map_err(|_| {
                    StorageError::Unsatisfiable("merge refusal count is invalid".into())
                })
            })
    }

    pub fn merge_refusal_get(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        id: &MergeToken,
    ) -> Result<Option<MergeRefusal>, StorageError> {
        let _guard = lock(&self.operation_lock);
        let Some((scope, epoch, _)) = self.merge_refusal_scope_unlocked(table, row_id, field)?
        else {
            return Ok(None);
        };
        field::decode_group_token(scope, id)?;
        Ok(self
            .merge_refusals_unlocked(table, row_id, field, epoch, scope)?
            .into_iter()
            .find(|item| item.token.bytes == id.bytes)
            .map(public_refusal))
    }

    pub fn merge_refusal_page_read(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        limit: usize,
        cursor: Option<&str>,
    ) -> Result<MergeRefusalPage, StorageError> {
        if limit == 0 || limit > REFUSAL_PAGE_MAX_ITEMS {
            return Err(StorageError::Unsatisfiable(format!(
                "merge refusal page size {limit} outside 1..={REFUSAL_PAGE_MAX_ITEMS}"
            )));
        }
        let _guard = lock(&self.operation_lock);
        let Some((scope, epoch, version)) =
            self.merge_refusal_scope_unlocked(table, row_id, field)?
        else {
            return Ok(MergeRefusalPage {
                page: Vec::new(),
                is_done: true,
                continue_cursor: String::new(),
            });
        };
        let ordered = self.merge_refusals_ordered_unlocked(table, row_id, field, epoch, scope)?;
        let selector = refusal_selector(table, row_id, field, &ordered);
        let cursor_codec = field::ScopedCursor {
            domain: REFUSAL_CURSOR_DOMAIN,
            key: self.merge_materialized_cursor_key_unlocked()?,
            scope: &scope,
            version,
            max_encoded_bytes: REFUSAL_CURSOR_MAX_BYTES,
        };
        let offset = cursor
            .map_or(Ok(0), |value| cursor_codec.decode(&selector, value))
            .map_err(StorageError::Unsatisfiable)
            .and_then(|value| {
                usize::try_from(value).map_err(|_| {
                    StorageError::Unsatisfiable("merge refusal cursor offset is invalid".into())
                })
            })?;
        if offset > ordered.len() {
            return Err(StorageError::Unsatisfiable(
                "merge refusal cursor is outside its retained page".into(),
            ));
        }
        let end = offset.saturating_add(limit).min(ordered.len());
        let is_done = end == ordered.len();
        Ok(MergeRefusalPage {
            page: ordered[offset..end]
                .iter()
                .cloned()
                .map(public_refusal)
                .collect(),
            is_done,
            continue_cursor: if is_done {
                String::new()
            } else {
                cursor_codec
                    .encode(&selector, u64::try_from(end).unwrap_or(u64::MAX))
                    .map_err(StorageError::Unsatisfiable)?
            },
        })
    }

    pub fn merge_refusal_remove(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        id: &MergeToken,
    ) -> Result<bool, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| {
            let Some((scope, epoch, _)) = self.merge_refusal_scope_unlocked(table, row_id, field)?
            else {
                return Ok(false);
            };
            field::decode_group_token(scope, id)?;
            let ordered =
                self.merge_refusals_ordered_unlocked(table, row_id, field, epoch, scope)?;
            let Some(index) = ordered.iter().position(|item| item.token.bytes == id.bytes) else {
                return Ok(false);
            };
            if index != 0 {
                return Err(StorageError::Unsatisfiable(
                    "merge refusal still has retained descendants".into(),
                ));
            }
            let refusal = &ordered[index];
            self.driver.execute(
                crate::sql::merge_state::delete_merge_effect(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(table.to_owned()),
                    text_value(row_id.to_owned()),
                    text_value(field.to_owned()),
                    Value::from_i64(epoch),
                    text_value(refusal.effect_id.clone()),
                ],
            )?;
            self.driver.execute(
                crate::sql::merge_state::delete_merge_refusal(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(table.to_owned()),
                    text_value(row_id.to_owned()),
                    text_value(field.to_owned()),
                    Value::from_i64(epoch),
                    Value::Blob(refusal.token.bytes.clone()),
                ],
            )?;
            Ok(true)
        })
    }

    fn merge_refusal_scope_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
    ) -> Result<Option<(merge::checkpoint::CausalScope, i64, i64)>, StorageError> {
        let Some(manifest) = self.merge_manifest_read_unlocked(table, row_id, field)? else {
            return Ok(None);
        };
        let Some(scope) = self.merge_lineage_scope_unlocked(table, row_id, field)? else {
            return Ok(None);
        };
        if scope.epoch != u64::try_from(manifest.epoch).unwrap_or(u64::MAX) {
            return Err(StorageError::Unsatisfiable(
                "merge refusal scope does not match its manifest".into(),
            ));
        }
        Ok(Some((scope, manifest.epoch, manifest.version)))
    }

    fn merge_refusals_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        epoch: i64,
        scope: merge::checkpoint::CausalScope,
    ) -> Result<Vec<StoredMergeRefusal>, StorageError> {
        let mut refusals = Vec::new();
        self.driver.run_rows(
            crate::sql::merge_state::read_merge_refusals(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(table.to_owned()),
                text_value(row_id.to_owned()),
                text_value(field.to_owned()),
                Value::from_i64(epoch),
            ],
            |row| {
                if refusals.len() == READ_CAP {
                    return Err(StorageError::Unsatisfiable(
                        "merge refusal recovery exceeds its retained bound".into(),
                    ));
                }
                let bytes = blob_at(row, 0)?;
                let token = MergeToken {
                    key: merge::token::group_token_key(&bytes),
                    bytes,
                };
                field::decode_group_token(scope, &token)?;
                let code =
                    MergeGroupRejectionCode::parse_wire(&text_at(row, 2)?).ok_or_else(|| {
                        StorageError::Unsatisfiable("invalid merge refusal code".into())
                    })?;
                refusals.push(StoredMergeRefusal {
                    token,
                    effect_id: text_at(row, 1)?,
                    code,
                    cause: MergeRecoveryCause {
                        code: optional_text_at(row, 3)?,
                        message: text_at(row, 4)?,
                    },
                });
                Ok(())
            },
        )?;
        Ok(refusals)
    }

    fn merge_refusals_ordered_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        epoch: i64,
        scope: merge::checkpoint::CausalScope,
    ) -> Result<Vec<StoredMergeRefusal>, StorageError> {
        let refusals = self.merge_refusals_unlocked(table, row_id, field, epoch, scope)?;
        let manifest = self
            .merge_manifest_read_unlocked(table, row_id, field)?
            .ok_or_else(|| StorageError::Unsatisfiable("refused merge field is missing".into()))?;
        let mut state = crate::field::MergeField::default();
        if let Some(checkpoint) = self.merge_checkpoint_read_unlocked(table, row_id, field, epoch)? {
            state.admit_checkpoint(&checkpoint.bytes)?;
        }
        for effect in self.merge_effects_for_manifest_unlocked(&manifest)? {
            state.admit(&effect.payload)?;
        }
        let mut groups = BTreeMap::new();
        for refusal in refusals {
            let effect = self
                .merge_effect_row_read_unlocked(table, row_id, field, epoch, &refusal.effect_id)?
                .ok_or_else(|| {
                    StorageError::Unsatisfiable("refused merge effect is missing".into())
                })?;
            let group =
                merge::decode_group_id(&effect.payload).map_err(StorageError::Unsatisfiable)?;
            groups.insert(group, refusal);
        }
        let descendants = state.with_materialized_engine(manifest.kind, |engine| {
            Ok(groups
                .keys()
                .map(|group| {
                    (
                        *group,
                        engine
                            .ordinary_group_descendants_including(group)
                            .into_iter()
                            .filter(|descendant| descendant != group)
                            .collect::<BTreeSet<_>>(),
                    )
                })
                .collect::<BTreeMap<_, _>>())
        })?;
        let mut ordered = Vec::with_capacity(groups.len());
        while !groups.is_empty() {
            let next = groups
                .iter()
                .filter(|(group, _)| {
                    descendants[*group]
                        .iter()
                        .all(|descendant| !groups.contains_key(descendant))
                })
                .max_by(|left, right| left.1.token.bytes.cmp(&right.1.token.bytes))
                .map(|(group, _)| *group)
                .ok_or_else(|| StorageError::Unsatisfiable("cyclic merge refusal graph".into()))?;
            ordered.push(groups.remove(&next).expect("selected retained refusal"));
        }
        Ok(ordered)
    }
}

fn bounded_cause(cause: &MergeRecoveryCause) -> MergeRecoveryCause {
    MergeRecoveryCause {
        code: cause.code.clone(),
        message: cause
            .message
            .chars()
            .take(REFUSAL_CAUSE_MESSAGE_MAX_SCALARS)
            .collect(),
    }
}

fn public_refusal(value: StoredMergeRefusal) -> MergeRefusal {
    MergeRefusal {
        id: value.token,
        code: value.code,
        cause: value.cause,
    }
}

fn refusal_selector(
    table: &str,
    row_id: &str,
    field: &str,
    ordered: &[StoredMergeRefusal],
) -> Vec<u8> {
    let mut selector = Vec::with_capacity(
        table.len()
            + row_id.len()
            + field.len()
            + ordered
                .iter()
                .map(|item| item.token.bytes.len())
                .sum::<usize>()
            + 32,
    );
    for value in [table, row_id, field] {
        selector.extend_from_slice(&(value.len() as u64).to_be_bytes());
        selector.extend_from_slice(value.as_bytes());
    }
    selector.extend_from_slice(&(ordered.len() as u64).to_be_bytes());
    for item in ordered {
        selector.extend_from_slice(&(item.token.bytes.len() as u64).to_be_bytes());
        selector.extend_from_slice(&item.token.bytes);
    }
    selector
}
