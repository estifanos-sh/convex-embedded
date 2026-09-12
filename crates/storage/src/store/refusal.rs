use std::collections::{BTreeMap, BTreeSet};

use turso_core::Value;

use super::{
    blob_at, int_at, lock, optional_text_at, text_at, text_value, validate_crdt_effect,
    EmbeddedStore,
};
use crate::crdt::{
    self, CrdtGroupRejectionCode, CrdtRecoveryCause, CrdtRefusal, CrdtRefusalPage, CrdtRejection,
    CrdtToken, REFUSAL_CAUSE_MESSAGE_MAX_SCALARS, REFUSAL_PAGE_MAX_ITEMS,
};
use crate::{StorageError, READ_CAP};

const REFUSAL_CURSOR_DOMAIN: &[u8] = b"convex-embedded/merge/refusal-cursor\0";
const REFUSAL_CURSOR_MAX_BYTES: usize = 256;

#[derive(Clone)]
struct StoredCrdtRefusal {
    token: CrdtToken,
    effect_id: String,
    code: CrdtGroupRejectionCode,
    cause: CrdtRecoveryCause,
}

impl EmbeddedStore {
    fn crdt_effects_for_manifest_unlocked(
        &self,
        manifest: &crate::types::CrdtFieldManifest,
    ) -> Result<Vec<crate::types::CrdtEffectRecord>, StorageError> {
        let mut effects = Vec::new();
        self.driver.run_rows(
            crate::sql::crdt_state::read_crdt_effects(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(manifest.table.clone()),
                text_value(manifest.row_id.clone()),
                text_value(manifest.field.clone()),
                Value::from_i64(manifest.epoch),
                Value::from_i64(i64::MIN),
                Value::from_i64(i64::MIN),
                text_value(String::new()),
                Value::from_i64(i64::try_from(READ_CAP.saturating_add(1)).unwrap_or(i64::MAX)),
            ],
            |row| {
                if effects.len() == READ_CAP {
                    return Err(StorageError::Unsatisfiable(
                        "CRDT refusal recovery exceeds its effect bound".into(),
                    ));
                }
                let kind = crate::types::CrdtFieldKind::parse_wire(&text_at(row, 2)?).ok_or_else(
                    || StorageError::Unsatisfiable("invalid CRDT effect kind".into()),
                )?;
                let status = crate::types::CrdtEffectStatus::parse_wire(&text_at(row, 5)?)
                    .ok_or_else(|| {
                        StorageError::Unsatisfiable("invalid CRDT effect status".into())
                    })?;
                let effect = crate::types::CrdtEffectRecord {
                    effect_id: text_at(row, 0)?,
                    actor_id: optional_text_at(row, 1)?,
                    table: manifest.table.clone(),
                    row_id: manifest.row_id.clone(),
                    field: manifest.field.clone(),
                    kind,
                    epoch: manifest.epoch,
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
                effects.push(effect);
                Ok(())
            },
        )?;
        Ok(effects)
    }

    pub(super) fn crdt_refusal_retain_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        root_effect_id: &str,
        rejection: &CrdtRejection,
    ) -> Result<(), StorageError> {
        let manifest = self
            .crdt_manifest_read_unlocked(table, row_id, field)?
            .ok_or_else(|| StorageError::Unsatisfiable("refused CRDT field is missing".into()))?;
        let scope = self
            .crdt_lineage_scope_unlocked(table, row_id, field)?
            .ok_or_else(|| StorageError::Unsatisfiable("refused CRDT lineage is missing".into()))?;
        if scope.epoch != u64::try_from(manifest.epoch).unwrap_or(u64::MAX) {
            return Err(StorageError::Unsatisfiable(
                "refused CRDT scope does not match its manifest".into(),
            ));
        }
        let (field_state, _) = self.crdt_repository_hydrate_unlocked(&manifest)?;
        let root = self
            .crdt_effect_read_unlocked(table, row_id, field, root_effect_id)?
            .ok_or_else(|| StorageError::Unsatisfiable("refused CRDT effect is missing".into()))?;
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
                "refused CRDT group is not materialized".into(),
            ));
        }
        let cause = bounded_cause(&rejection.cause);
        for effect in self.crdt_effects_for_manifest_unlocked(&manifest)? {
            if effect.status != crate::types::CrdtEffectStatus::Pending {
                continue;
            }
            let Ok(group) = merge::decode_group_id(&effect.payload) else {
                continue;
            };
            if !descendants.contains(&group) {
                continue;
            }
            let token = crdt::group_token(scope, &group)?;
            let code = if group == root_group {
                rejection.code
            } else {
                CrdtGroupRejectionCode::DependencyRejected
            };
            self.driver.execute(
                crate::sql::crdt_state::write_crdt_refusal(),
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
                crate::sql::crdt_state::reject_crdt_effect(),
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

    pub fn crdt_refusal_count(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
    ) -> Result<usize, StorageError> {
        let _guard = lock(&self.operation_lock);
        let Some((_, epoch, _)) = self.crdt_refusal_scope_unlocked(table, row_id, field)? else {
            return Ok(0);
        };
        self.driver
            .run_row(
                crate::sql::crdt_state::count_crdt_refusals(),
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
                    StorageError::Unsatisfiable("CRDT refusal count is invalid".into())
                })
            })
    }

    pub fn crdt_refusal_get(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        id: &CrdtToken,
    ) -> Result<Option<CrdtRefusal>, StorageError> {
        let _guard = lock(&self.operation_lock);
        let Some((scope, epoch, _)) = self.crdt_refusal_scope_unlocked(table, row_id, field)?
        else {
            return Ok(None);
        };
        crdt::decode_group_token(scope, id)?;
        Ok(self
            .crdt_refusals_unlocked(table, row_id, field, epoch, scope)?
            .into_iter()
            .find(|item| item.token.bytes == id.bytes)
            .map(public_refusal))
    }

    pub fn crdt_refusal_page_read(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        limit: usize,
        cursor: Option<&str>,
    ) -> Result<CrdtRefusalPage, StorageError> {
        if limit == 0 || limit > REFUSAL_PAGE_MAX_ITEMS {
            return Err(StorageError::Unsatisfiable(format!(
                "CRDT refusal page size {limit} outside 1..={REFUSAL_PAGE_MAX_ITEMS}"
            )));
        }
        let _guard = lock(&self.operation_lock);
        let Some((scope, epoch, version)) =
            self.crdt_refusal_scope_unlocked(table, row_id, field)?
        else {
            return Ok(CrdtRefusalPage {
                page: Vec::new(),
                is_done: true,
                continue_cursor: String::new(),
            });
        };
        let ordered = self.crdt_refusals_ordered_unlocked(table, row_id, field, epoch, scope)?;
        let selector = refusal_selector(table, row_id, field, &ordered);
        let cursor_codec = crdt::ScopedCursor {
            domain: REFUSAL_CURSOR_DOMAIN,
            key: self.crdt_materialized_cursor_key_unlocked()?,
            scope: &scope,
            version,
            max_encoded_bytes: REFUSAL_CURSOR_MAX_BYTES,
        };
        let offset = cursor
            .map_or(Ok(0), |value| cursor_codec.decode(&selector, value))
            .map_err(StorageError::Unsatisfiable)
            .and_then(|value| {
                usize::try_from(value).map_err(|_| {
                    StorageError::Unsatisfiable("CRDT refusal cursor offset is invalid".into())
                })
            })?;
        if offset > ordered.len() {
            return Err(StorageError::Unsatisfiable(
                "CRDT refusal cursor is outside its retained page".into(),
            ));
        }
        let end = offset.saturating_add(limit).min(ordered.len());
        let is_done = end == ordered.len();
        Ok(CrdtRefusalPage {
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

    pub fn crdt_refusal_remove(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        id: &CrdtToken,
    ) -> Result<bool, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| {
            let Some((scope, epoch, _)) = self.crdt_refusal_scope_unlocked(table, row_id, field)?
            else {
                return Ok(false);
            };
            crdt::decode_group_token(scope, id)?;
            let ordered =
                self.crdt_refusals_ordered_unlocked(table, row_id, field, epoch, scope)?;
            let Some(index) = ordered.iter().position(|item| item.token.bytes == id.bytes) else {
                return Ok(false);
            };
            if index != 0 {
                return Err(StorageError::Unsatisfiable(
                    "CRDT refusal still has retained descendants".into(),
                ));
            }
            let refusal = &ordered[index];
            self.driver.execute(
                crate::sql::crdt_state::delete_crdt_effect(),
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
                crate::sql::crdt_state::delete_crdt_refusal(),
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

    fn crdt_refusal_scope_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
    ) -> Result<Option<(merge::checkpoint::CausalScope, i64, i64)>, StorageError> {
        let Some(manifest) = self.crdt_manifest_read_unlocked(table, row_id, field)? else {
            return Ok(None);
        };
        let Some(scope) = self.crdt_lineage_scope_unlocked(table, row_id, field)? else {
            return Ok(None);
        };
        if scope.epoch != u64::try_from(manifest.epoch).unwrap_or(u64::MAX) {
            return Err(StorageError::Unsatisfiable(
                "CRDT refusal scope does not match its manifest".into(),
            ));
        }
        Ok(Some((scope, manifest.epoch, manifest.version)))
    }

    fn crdt_refusals_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        epoch: i64,
        scope: merge::checkpoint::CausalScope,
    ) -> Result<Vec<StoredCrdtRefusal>, StorageError> {
        let mut refusals = Vec::new();
        self.driver.run_rows(
            crate::sql::crdt_state::read_crdt_refusals(),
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
                        "CRDT refusal recovery exceeds its retained bound".into(),
                    ));
                }
                let bytes = blob_at(row, 0)?;
                let token = CrdtToken {
                    key: merge::token::group_token_key(&bytes),
                    bytes,
                };
                crdt::decode_group_token(scope, &token)?;
                let code =
                    CrdtGroupRejectionCode::parse_wire(&text_at(row, 2)?).ok_or_else(|| {
                        StorageError::Unsatisfiable("invalid CRDT refusal code".into())
                    })?;
                refusals.push(StoredCrdtRefusal {
                    token,
                    effect_id: text_at(row, 1)?,
                    code,
                    cause: CrdtRecoveryCause {
                        code: optional_text_at(row, 3)?,
                        message: text_at(row, 4)?,
                    },
                });
                Ok(())
            },
        )?;
        Ok(refusals)
    }

    fn crdt_refusals_ordered_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        epoch: i64,
        scope: merge::checkpoint::CausalScope,
    ) -> Result<Vec<StoredCrdtRefusal>, StorageError> {
        let refusals = self.crdt_refusals_unlocked(table, row_id, field, epoch, scope)?;
        let manifest = self
            .crdt_manifest_read_unlocked(table, row_id, field)?
            .ok_or_else(|| StorageError::Unsatisfiable("refused CRDT field is missing".into()))?;
        let mut state = crate::crdt::CrdtField::default();
        if let Some(checkpoint) = self.crdt_checkpoint_read_unlocked(table, row_id, field, epoch)? {
            state.admit_checkpoint(&checkpoint.bytes)?;
        }
        for effect in self.crdt_effects_for_manifest_unlocked(&manifest)? {
            state.admit(&effect.payload)?;
        }
        let mut groups = BTreeMap::new();
        for refusal in refusals {
            let effect = self
                .crdt_effect_row_read_unlocked(table, row_id, field, epoch, &refusal.effect_id)?
                .ok_or_else(|| {
                    StorageError::Unsatisfiable("refused CRDT effect is missing".into())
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
                .ok_or_else(|| StorageError::Unsatisfiable("cyclic CRDT refusal graph".into()))?;
            ordered.push(groups.remove(&next).expect("selected retained refusal"));
        }
        Ok(ordered)
    }
}

fn bounded_cause(cause: &CrdtRecoveryCause) -> CrdtRecoveryCause {
    CrdtRecoveryCause {
        code: cause.code.clone(),
        message: cause
            .message
            .chars()
            .take(REFUSAL_CAUSE_MESSAGE_MAX_SCALARS)
            .collect(),
    }
}

fn public_refusal(value: StoredCrdtRefusal) -> CrdtRefusal {
    CrdtRefusal {
        id: value.token,
        code: value.code,
        cause: value.cause,
    }
}

fn refusal_selector(
    table: &str,
    row_id: &str,
    field: &str,
    ordered: &[StoredCrdtRefusal],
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
