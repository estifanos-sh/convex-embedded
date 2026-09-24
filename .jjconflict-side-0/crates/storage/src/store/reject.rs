use crate::sql;
use std::collections::BTreeSet;

use turso_core::Value;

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

#[cfg(test)]
mod tests {
    use crate::{
        ColValue, CommitOptions, DocWrite, EmbeddedStore, FieldAt, IdMapping, IdMappingContent,
        MergeAuthorPlan, MergeFieldAuthorRequest, MergeFieldDef, MergeFieldKind,
        MergeMaterializedReadRequest, MergeOp, MergeOperation, RemoteSettlementOutcome,
        RemoteSettlementWrite, RowKey, StoreSchema, TableDef, TablePlacement, WriteBatch,
    };
    use serde_json::{json, Value};

    fn store() -> EmbeddedStore {
        let path = std::env::temp_dir().join(format!(
            "convex_embedded_rejected_listing_{}_{}.db",
            std::process::id(),
            crate::clock::wall_ns().unwrap_or_default()
        ));
        let store = EmbeddedStore::open(path.to_str().expect("utf-8 path"), "", "").expect("open");
        store
            .setup(&StoreSchema {
                hash: "1".repeat(64),
                setup_hash: String::new(),
                tables: vec![TableDef {
                    name: "issues".to_owned(),
                    placement: TablePlacement::Replicated,
                    columns: Vec::new(),
                    merge_fields: vec![MergeFieldDef {
                        field: "body".to_owned(),
                        kind: MergeFieldKind::Doc,
                        optional: false,
                        projection: None,
                        member: None,
                    }],
                    local_fields: Vec::new(),
                    document: None,
                    indexes: Vec::new(),
                }],
            })
            .expect("setup");
        store
            .doc()
            .commit(
                WriteBatch {
                    doc_writes: vec![DocWrite {
                        table: "issues".to_owned(),
                        id: "row-1".to_owned(),
                        data: r#"{"body":{}}"#.to_owned(),
                        cols: Vec::<(String, ColValue)>::new(),
                        creation_time: 1.0,
                    }],
                    fresh_ids: vec![RowKey {
                        table: "issues".to_owned(),
                        document_id: "row-1".to_owned(),
                    }],
                    ..WriteBatch::default()
                },
                &CommitOptions::default(),
            )
            .expect("insert the row");
        store
            .id()
            .write(&IdMapping {
                table: "issues".to_owned(),
                local_id: "row-1".to_owned(),
                mapping: IdMappingContent::Mapped {
                    convex_id: "hosted-1".to_owned(),
                },
                created_time: 1,
                updated_time: 1,
            })
            .expect("map the row");
        store
    }

    /// Authors `title = value` and commits it as one local mutation, queueing its push envelope.
    fn title(store: &EmbeddedStore, mutation: &str, value: &str) -> (String, i64) {
        let execution = store
            .merge()
            .author()
            .execute(
                MergeFieldAuthorRequest {
                    table: "issues".to_owned(),
                    row_id: "row-1".to_owned(),
                    field: "body".to_owned(),
                    kind: MergeFieldKind::Doc,
                },
                MergeAuthorPlan::from_json(
                    &json!({
                        "commands": [{
                            "type": "mapAssign",
                            "slot": 0,
                            "target": { "type": "root" },
                            "key": "title",
                            "value": { "type": "string", "value": value },
                        }],
                        "result": { "type": "null" },
                    })
                    .to_string(),
                )
                .expect("plan"),
            )
            .expect("author");
        let committed = store
            .doc()
            .commit(
                WriteBatch {
                    merge_ops: vec![MergeOp {
                        row: RowKey {
                            table: "issues".to_owned(),
                            document_id: "row-1".to_owned(),
                        },
                        field: "body".to_owned(),
                        seed: None,
                        operation: MergeOperation::FieldMerge {
                            update: execution.update,
                        },
                    }],
                    ..WriteBatch::default()
                },
                &CommitOptions::default(),
            )
            .expect("commit the group");
        let op = committed.merge_ops.first().expect("one merge effect");
        let envelope = json!({
            "merge": [{
                "table": op.table,
                "rowId": op.row_id,
                "field": op.field,
                "effectId": op.effect_id,
                "hash": op.hash,
            }],
        })
        .to_string();
        store
            .read(|txn| {
                txn.atomic(|| {
                    txn.commit_seq_note(committed.commit_seq);
                    txn.driver.execute(
                        crate::sql::replication::WRITE_REMOTE_CURSOR,
                        vec![
                            super::text_value(txn.identity_key),
                            super::text_value(format!(
                                "{}{mutation}",
                                super::super::REMOTE_PUSH_ENVELOPE_PREFIX
                            )),
                            turso_core::Value::from_i64(committed.commit_seq),
                            super::text_value(&envelope),
                            turso_core::Value::from_i64(10),
                        ],
                    )?;
                    txn.origin_write(
                        super::super::OriginKind::PushEnvelope,
                        mutation.as_bytes(),
                        envelope.as_bytes(),
                    )
                })
            })
            .expect("queue the push envelope");
        (execution.group_id.key, committed.commit_seq)
    }

    fn listing(store: &EmbeddedStore) -> Value {
        let request = MergeMaterializedReadRequest::from_json(
            &json!({
                "address": { "kind": "map", "ref": null },
                "method": "operation.list",
                "args": { "key": "title", "paginationOpts": { "numItems": 64, "cursor": null } },
            })
            .to_string(),
        )
        .expect("request");
        let answer = store
            .merge()
            .materialized()
            .read(&FieldAt::new("issues", "row-1", "body"), request)
            .expect("read")
            .expect("field state");
        serde_json::from_str(&answer.into_json()).expect("json")
    }

    fn groups(listing: &Value) -> Vec<String> {
        listing["page"]
            .as_array()
            .expect("page")
            .iter()
            .map(|entry| {
                entry["groupId"]["key"]
                    .as_str()
                    .expect("group key")
                    .to_owned()
            })
            .collect()
    }

    #[test]
    fn a_rejected_groups_contributions_leave_every_listing() {
        let store = store();
        let (kept, _) = title(&store, "kept", "kept");
        let (refused, commit_seq) = title(&store, "refused", "refused");
        let before = listing(&store);
        assert_eq!(before["total"], "2");
        assert_eq!(groups(&before), vec![refused.clone(), kept.clone()]);

        store
            .remote()
            .settlement()
            .write(&RemoteSettlementWrite {
                mutation_id: "refused".to_owned(),
                expected_commit_seq: commit_seq,
                now_ms: 20,
                outcome: RemoteSettlementOutcome::Rejected {
                    rejection: crate::Rejection::Rejected,
                    schedules: Vec::new(),
                    targets: Vec::new(),
                    projections: Vec::new(),
                },
            })
            .expect("settle the refused group rejected");

        let after = listing(&store);
        assert_eq!(after["total"], "1");
        assert_eq!(groups(&after), vec![kept]);
        assert_eq!(after["page"][0]["disposition"], "current");
    }
}
