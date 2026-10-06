use super::{
    durable_doc_data, map_json_path, millis, parse_json_row, set_json_path, wall_ms, DirtyHead,
    MergeField, RevKey, RowChangeOp, RowKey, StorageError, TableDef, Txn, WriteBatch,
};
use crate::keyspace::revisions::Base;

/// Who a row is materialized for: a caller, who is answered the typed `limitExceeded` in place of
/// an inline merge field past a Convex document's bounds, or the store itself, which reads what
/// it holds so a pull or a commit never stalls on a projection the deployment's order produced.
#[derive(Clone, Copy)]
pub(super) enum Reader {
    Caller,
    Store,
}

impl Txn<'_> {
    pub(super) fn materialize_dirty_head_for_row(
        &self,
        table: &str,
        document_id: &str,
    ) -> Result<(), StorageError> {
        let Some(head) = self.read_dirty_head(table, document_id)? else {
            return Ok(());
        };
        self.materialize_dirty_head_state(&head)
    }

    pub(super) fn read_dirty_head(
        &self,
        table: &str,
        document_id: &str,
    ) -> Result<Option<DirtyHead>, StorageError> {
        let identity = self.identity_key.read();
        let row = RowKey {
            table: table.to_owned(),
            document_id: document_id.to_owned(),
        };
        Ok(self
            .driver
            .keys(&mut |keys| keys.dirty_read(&identity, &row))?
            .map(DirtyHead::new))
    }

    pub(super) fn clear_pending_row(
        &self,
        table: &str,
        document_id: &str,
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        let row = RowKey {
            table: table.to_owned(),
            document_id: document_id.to_owned(),
        };
        self.driver
            .keys(&mut |keys| keys.dirty_delete(&identity, &row))
    }

    #[inline(never)]
    pub(super) fn write_dirty_heads_for_batch(
        &self,
        commit_seq: i64,
        batch: &WriteBatch,
        rows: &super::batch::BatchRows<'_>,
    ) -> Result<(), StorageError> {
        let logical_clock = self.store().clock.lock().now(wall_ms()?);
        let now_ms = millis(logical_clock);
        for doc_write in &batch.doc_writes {
            self.write_dirty_head(
                &RowKey {
                    document_id: doc_write.id.clone(),
                    table: doc_write.table.clone(),
                },
                RowChangeOp::Write,
                commit_seq,
                now_ms,
                logical_clock,
                rows.fresh(&doc_write.table, &doc_write.id),
            )?;
        }
        for delete in &batch.deletes {
            self.write_dirty_head(
                &RowKey {
                    document_id: delete.id.clone(),
                    table: delete.table.clone(),
                },
                RowChangeOp::Delete,
                commit_seq,
                now_ms,
                logical_clock,
                false,
            )?;
        }
        Ok(())
    }

    pub(super) fn write_dirty_head(
        &self,
        row: &RowKey,
        op: RowChangeOp,
        commit_seq: i64,
        now_ms: i64,
        logical_clock: f64,
        fresh: bool,
    ) -> Result<(), StorageError> {
        self.commit_seq_note(commit_seq);
        let identity = self.identity_key.read();
        let mut base = if fresh {
            None
        } else {
            let head = self.remote_doc_read(&row.table, &row.document_id)?;
            Some(Base {
                server_document_id: head.as_ref().map(|head| head.server_document_id.clone()),
                projection_hash: head.as_ref().and_then(|head| head.server_base.clone()),
                root_id: head.as_ref().and_then(|head| head.current_root_id.clone()),
                node_id: head.and_then(|head| head.current_node_id),
            })
        };
        self.driver.keys(&mut |keys| {
            keys.dirty_write(
                &identity,
                row,
                op,
                commit_seq,
                now_ms,
                logical_clock,
                base.take(),
            )
        })
    }

    pub(super) fn materialize_dirty_head_state(
        &self,
        head: &DirtyHead,
    ) -> Result<(), StorageError> {
        let table_def = self.store().def(&head.row.table)?;
        let key = RevKey {
            rev_id: "main".to_owned(),
            row: head.row.clone(),
        };
        let projection = match head.change.op {
            RowChangeOp::Write => {
                let Some(row) = self.materialized_doc_row(&head.row)? else {
                    return Ok(());
                };
                Some(durable_doc_data(&table_def, &row, &[])?)
            }
            RowChangeOp::Delete => None,
        };
        let existing = self.read_rev(&key)?;
        if let Some(existing) = existing.as_ref() {
            let current = crate::field::rev_doc_read(existing, &head.row.document_id)?;
            if current == projection {
                return Ok(());
            }
        }
        let state = crate::field::projection_to_state(
            &head.row,
            Some(table_def.as_ref()),
            projection.as_deref(),
            head.updated_time,
        )?;
        self.rev_checkpoint_write(&state, head.updated_time)?;
        Ok(())
    }

    pub(super) fn materialized_doc_row(
        &self,
        row: &RowKey,
    ) -> Result<Option<String>, StorageError> {
        self.doc_read(&row.table, &row.document_id)
    }

    pub(super) fn materialize_merge_row_fields(
        &self,
        table: &TableDef,
        fields: &[crate::types::MergeFieldDef],
        (id, stored): (&str, &str),
        reader: Reader,
    ) -> Result<String, StorageError> {
        if fields.is_empty() {
            return Ok(stored.to_owned());
        }
        let ids = [id.to_owned()];
        let manifests = self.merge_manifests_page_read(&table.name, &ids, fields)?;
        self.materialize_merge_row_with_manifests(table, fields, (id, stored), &manifests, reader)
    }

    pub(super) fn materialize_merge_rows_fields(
        &self,
        table: &TableDef,
        fields: &[crate::types::MergeFieldDef],
        docs: &[(String, String)],
        reader: Reader,
    ) -> Result<Vec<String>, StorageError> {
        if fields.is_empty() {
            return Ok(docs.iter().map(|(_, stored)| stored.clone()).collect());
        }
        let ids: Vec<String> = docs.iter().map(|(id, _)| id.clone()).collect();
        let manifests = self.merge_manifests_page_read(&table.name, &ids, fields)?;
        docs.iter()
            .map(|(id, stored)| {
                self.materialize_merge_row_with_manifests(
                    table,
                    fields,
                    (id, stored),
                    &manifests,
                    reader,
                )
            })
            .collect()
    }

    fn materialize_merge_row_with_manifests(
        &self,
        table: &TableDef,
        fields: &[crate::types::MergeFieldDef],
        (id, stored): (&str, &str),
        manifests: &super::MergeManifestIndex,
        reader: Reader,
    ) -> Result<String, StorageError> {
        if fields.is_empty() {
            return Ok(stored.to_owned());
        }
        let serde_json::Value::Object(mut object) = parse_json_row(stored)? else {
            return Err(StorageError::Decode {
                expected: "stored document JSON object",
                index: 0,
                got: stored.chars().take(16).collect(),
            });
        };
        let by_field = manifests.get(id);
        for field in fields {
            let manifest = by_field.and_then(|fields| fields.get(&field.field));
            if let (Reader::Caller, Some(manifest)) = (reader, manifest) {
                if !manifest.held {
                    return Err(StorageError::FieldPending(format!(
                        "{}.{} of {id}",
                        table.name, field.field
                    )));
                }
            }
            let value = manifest
                .map(|manifest| {
                    self.merge_repository_value_for_manifest(
                        manifest,
                        field.kind,
                        field.shape.as_ref(),
                    )
                })
                .transpose()?
                .flatten()
                .map(|value| match reader {
                    Reader::Caller => crate::field::Bounds::checked(value),
                    Reader::Store => Ok(value),
                })
                .transpose()?;
            let Some(value) = value else {
                if !field.optional && map_json_path(&object, &field.field).is_none() {
                    let empty = crate::field::merge_doc_value(
                        &MergeField::default(),
                        field.kind,
                        field.shape.as_ref(),
                    )?;
                    set_json_path(&mut object, &field.field, empty);
                }
                continue;
            };
            let mut value = value;
            self.localize_ids(table, &field.field, &mut value)?;
            set_json_path(&mut object, &field.field, value);
        }
        Ok(crate::field::encode_json_iteratively(
            serde_json::Value::Object(object),
        ))
    }

    /// Rewrites each `v.id` the table declares inside a collaborative value from the row's
    /// lineage id, as the group holds it, to this replica's id for the row (AGENTS.md, "Row
    /// lineage"). An id this replica minted, or one it adopted from a pull, is its own; a hosted
    /// id names the row this replica holds under it, or the id it would give the row on pull.
    pub(super) fn localize_ids(
        &self,
        table: &TableDef,
        field: &str,
        value: &mut serde_json::Value,
    ) -> Result<(), StorageError> {
        let Some(validator) = table
            .document
            .as_ref()
            .and_then(|document| field_validator(document, field))
        else {
            return Ok(());
        };
        let mut ids = Vec::new();
        collect_ids(validator, value, &mut ids);
        for (owner, id) in ids {
            if crate::types::LocalDocumentId::decode(owner, id).is_some() {
                continue;
            }
            let local = self
                .local_id_for_server(owner, id)?
                .unwrap_or_else(|| super::remote::remote_doc_id_encode(owner, id));
            *id = local;
        }
        Ok(())
    }
}

/// The validator of `field`, a dotted path, inside a table's document validator.
fn field_validator<'a>(
    document: &'a serde_json::Value,
    field: &str,
) -> Option<&'a serde_json::Value> {
    let mut validator = document;
    for segment in field.split('.') {
        validator = validator.get("value")?.get(segment)?.get("fieldType")?;
    }
    Some(validator)
}

/// Each string `value` holds where `validator` declares a `v.id`, with the table it names.
fn collect_ids<'v>(
    validator: &'v serde_json::Value,
    value: &'v mut serde_json::Value,
    ids: &mut Vec<(&'v str, &'v mut String)>,
) {
    let kind = validator.get("type").and_then(serde_json::Value::as_str);
    match (kind, value) {
        (Some("id"), serde_json::Value::String(id)) => {
            if let Some(owner) = validator
                .get("tableName")
                .and_then(serde_json::Value::as_str)
            {
                ids.push((owner, id));
            }
        }
        (Some("object"), serde_json::Value::Object(object)) => {
            let Some(fields) = validator
                .get("value")
                .and_then(serde_json::Value::as_object)
            else {
                return;
            };
            for (name, child) in object.iter_mut() {
                if let Some(inner) = fields.get(name).and_then(|field| field.get("fieldType")) {
                    collect_ids(inner, child, ids);
                } else if name == "children" {
                    // A tree renders each node with the `children` its validator never declares
                    // (a validated object cannot hold an undeclared key), each a node alike.
                    if let serde_json::Value::Array(nodes) = child {
                        for node in nodes {
                            collect_ids(validator, node, ids);
                        }
                    }
                }
            }
        }
        (Some("array"), serde_json::Value::Array(items)) => {
            if let Some(inner) = validator.get("value") {
                for item in items {
                    collect_ids(inner, item, ids);
                }
            }
        }
        (Some("record"), serde_json::Value::Object(object)) => {
            if let Some(inner) = validator
                .get("values")
                .and_then(|values| values.get("fieldType"))
            {
                for child in object.values_mut() {
                    collect_ids(inner, child, ids);
                }
            }
        }
        (Some("union"), value) => {
            // A union names an id when one member does; the first such member decides.
            let members = validator.get("value").and_then(serde_json::Value::as_array);
            if let Some(member) = members
                .into_iter()
                .flatten()
                .find(|member| member.get("type").and_then(serde_json::Value::as_str) == Some("id"))
            {
                collect_ids(member, value, ids);
            }
        }
        _ => {}
    }
}
